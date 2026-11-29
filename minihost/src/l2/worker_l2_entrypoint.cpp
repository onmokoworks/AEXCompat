#include "worker_l2_entrypoint.hpp"

#include "worker_l2_render_abi.hpp"

#include <algorithm>
#include <array>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <cwchar>
#include <limits>
#include <sstream>
#include <utility>
#include <vector>

namespace aexcompat::l2_detail {

// PiPL-driven Effect entrypoint discovery (issue #84). The loader must decide
// the plug-in ABI from the plug-in's own PiPL resource (Kind + CodeWin64X86),
// not from a fixed export name, so an Effect whose entrypoint is not literally
// "EffectMain" (for example OLM's lowercase entryPointFunc) is discovered and
// an AEGP is never handed to the Effect selector. Bounded and fail-closed:
// malformed, ambiguous, or non-Effect PiPL is rejected before any selector runs.
// Ported from the reviewed/audited implementation on codex/issue84-pipl-entrypoint.
const char* unresolved_entrypoint_plugin_kind(PiplPluginKind kind) {
  return kind == PiplPluginKind::Aegp
             ? "aegp_candidate"
             : (kind == PiplPluginKind::Invalid
                    ? "invalid_pipl"
                    : "unknown_no_effect_entrypoint");
}

std::string unresolved_entrypoint_report_json(PiplPluginKind kind) {
  return std::string("{\"plugin_kind\":\"") +
         unresolved_entrypoint_plugin_kind(kind) + "\"}";
}

namespace {

uint32_t read_pipl_u32(const unsigned char* bytes) {
  return uint32_t(bytes[0]) | (uint32_t(bytes[1]) << 8) |
      (uint32_t(bytes[2]) << 16) | (uint32_t(bytes[3]) << 24);
}

bool pipl_tag(const unsigned char* bytes, const char (&tag)[5]) {
  return std::memcmp(bytes, tag, 4) == 0;
}

bool terminal_zero_ae_reserved_property(const unsigned char* bytes,
                                        std::size_t size) {
  // Some shipping Boris Continuum PiPLs append the public AE_Reserved
  // (8BIM/aeRD) zero property without including it in PIPropertyList::count.
  // Accept only that exact, complete 20-byte record; all other trailing data
  // remains invalid and fail-closed.
  return bytes && size == 20 && pipl_tag(bytes, "MIB8") &&
      pipl_tag(bytes + 4, "DRea") && read_pipl_u32(bytes + 8) == 0 &&
      read_pipl_u32(bytes + 12) == 4 && read_pipl_u32(bytes + 16) == 0;
}

bool terminal_match_name_reserved_info_length_drift(
    const unsigned char* bytes, std::size_t size, uint32_t declared_length,
    uint32_t property_index, uint32_t property_count,
    uint32_t& corrected_length) {
  // Two shipping Boris obsolete stubs overstate the final eMNA data length by
  // exactly eight bytes, swallowing only the vendor/key of the following
  // public AE_Reserved_Info property. Recover solely when the entire remaining
  // structure is exact: padded Pascal match name, aeFL(value 8), then the
  // already-supported count-external aeRD(value 0). This is not a generic
  // Pascal-string or property-length repair.
  if (!bytes || size == 0 || property_index + 2 != property_count) return false;
  const uint32_t string_length = uint32_t(bytes[0]) + 1U;
  if (string_length > std::numeric_limits<uint32_t>::max() - 3U) return false;
  const uint32_t padded_length = (string_length + 3U) & ~3U;
  if (declared_length != padded_length + 8U ||
      size != std::size_t(padded_length) + 40U) return false;
  for (uint32_t index = string_length; index < padded_length; ++index)
    if (bytes[index] != 0) return false;
  const unsigned char* reserved_info = bytes + padded_length;
  if (!pipl_tag(reserved_info, "MIB8") ||
      !pipl_tag(reserved_info + 4, "LFea") ||
      read_pipl_u32(reserved_info + 8) != 0 ||
      read_pipl_u32(reserved_info + 12) != 4 ||
      read_pipl_u32(reserved_info + 16) != 8 ||
      !terminal_zero_ae_reserved_property(reserved_info + 20, 20))
    return false;
  corrected_length = padded_length;
  return true;
}

bool valid_export_symbol(const unsigned char* bytes, std::size_t size,
                         std::string& symbol) {
  if (size == 0 || size > 256) return false;
  const void* terminator = std::memchr(bytes, 0, size);
  if (!terminator) return false;
  const std::size_t length = static_cast<const unsigned char*>(terminator) - bytes;
  if (length == 0 || length > 127) return false;
  if (!(bytes[0] == '_' || (bytes[0] >= 'A' && bytes[0] <= 'Z') ||
        (bytes[0] >= 'a' && bytes[0] <= 'z'))) return false;
  for (std::size_t index = 1; index < length; ++index) {
    const unsigned char value = bytes[index];
    if (!(value == '_' || (value >= 'A' && value <= 'Z') ||
          (value >= 'a' && value <= 'z') || (value >= '0' && value <= '9')))
      return false;
  }
  for (std::size_t index = length + 1; index < size; ++index)
    if (bytes[index] != 0) return false;
  symbol.assign(reinterpret_cast<const char*>(bytes), length);
  return true;
}

PiplEntrypoint parse_pipl_entrypoint(const unsigned char* bytes, std::size_t size) {
  PiplEntrypoint result;
  if (!bytes || size < 10 || size > 1024 * 1024) {
    result.kind = PiplPluginKind::Invalid;
    return result;
  }
  // Adobe's Windows PiPL resource serialization has a 10-byte list header:
  // a little-endian 32-bit version followed by a padded 16-bit count tuple
  // (0, count, 0). This is the layout emitted by the SDK PiPL tool/RC files.
  const uint32_t version = read_pipl_u32(bytes);
  const uint32_t count = uint32_t(bytes[6]) | (uint32_t(bytes[7]) << 8);
  if (version > 1 || bytes[4] != 0 || bytes[5] != 0 || bytes[8] != 0 ||
      bytes[9] != 0 || count == 0 || count > 256) {
    result.kind = PiplPluginKind::Invalid;
    return result;
  }
  bool saw_kind = false;
  bool saw_code = false;
  std::array<unsigned char, 4> kind{};
  std::string symbol;
  std::size_t offset = 10;
  for (uint32_t index = 0; index < count; ++index) {
    if (offset > size || size - offset < 16) {
      result.kind = PiplPluginKind::Invalid;
      return result;
    }
    const unsigned char* property = bytes + offset;
    uint32_t length = read_pipl_u32(property + 12);
    const bool adobe_vendor = pipl_tag(property, "MIB8");
    offset += 16;
    if (adobe_vendor && pipl_tag(property + 4, "ANMe")) {
      uint32_t corrected_length{};
      if (terminal_match_name_reserved_info_length_drift(
              bytes + offset, size - offset, length, index, count,
              corrected_length))
        length = corrected_length;
    }
    if (length > size - offset || length > std::numeric_limits<uint32_t>::max() - 3U) {
      result.kind = PiplPluginKind::Invalid;
      return result;
    }
    const uint32_t padded_length = (length + 3U) & ~3U;
    if (padded_length > size - offset) {
      result.kind = PiplPluginKind::Invalid;
      return result;
    }
    // PiPL four-character constants are stored as little-endian DWORD bytes
    // in Windows resources (for example PIKindProperty 'kind' is "dnik").
    if (adobe_vendor && pipl_tag(property + 4, "dnik")) {
      if (saw_kind || length != 4) {
        result.kind = PiplPluginKind::Invalid;
        return result;
      }
      std::copy_n(bytes + offset, 4, kind.begin());
      saw_kind = true;
    } else if (adobe_vendor && pipl_tag(property + 4, "4668")) {
      if (saw_code || !valid_export_symbol(bytes + offset, length, symbol)) {
        result.kind = PiplPluginKind::Invalid;
        return result;
      }
      saw_code = true;
    }
    for (uint32_t padding = length; padding < padded_length; ++padding)
      if (bytes[offset + padding] != 0) {
        result.kind = PiplPluginKind::Invalid;
        return result;
      }
    offset += padded_length;
  }
  if (offset != size) {
    if (!terminal_zero_ae_reserved_property(bytes + offset, size - offset)) {
      result.kind = PiplPluginKind::Invalid;
      return result;
    }
    offset = size;
  }
  if (!saw_kind) {
    result.kind = PiplPluginKind::Invalid;
    return result;
  }
  if (std::memcmp(kind.data(), "TKFe", 4) == 0) {
    if (!saw_code) result.kind = PiplPluginKind::Invalid;
    else {
      result.kind = PiplPluginKind::Effect;
      result.symbol = std::move(symbol);
    }
  } else if (std::memcmp(kind.data(), "xgEA", 4) == 0) {
    result.kind = PiplPluginKind::Aegp;
  } else {
    result.kind = PiplPluginKind::Unknown;
  }
  return result;
}

struct PiplResourceName {
  bool integer{};
  WORD id{};
  std::wstring text;
};

BOOL CALLBACK collect_pipl_resource(HMODULE, LPCWSTR, LPWSTR name, LONG_PTR context) {
  auto* names = reinterpret_cast<std::vector<PiplResourceName>*>(context);
  if (names->size() >= 64) return FALSE;
  PiplResourceName copy;
  if (IS_INTRESOURCE(name)) {
    copy.integer = true;
    copy.id = LOWORD(reinterpret_cast<ULONG_PTR>(name));
  } else {
    if (!name || std::wcslen(name) > 255) return FALSE;
    copy.text = name;
  }
  names->push_back(std::move(copy));
  return TRUE;
}

BOOL CALLBACK collect_pipl_language(HMODULE, LPCWSTR, LPCWSTR, WORD language,
                                    LONG_PTR context) {
  auto* languages = reinterpret_cast<std::vector<WORD>*>(context);
  if (languages->size() >= 8) return FALSE;
  languages->push_back(language);
  return TRUE;
}

PiplEntrypoint discover_pipl_entrypoint(HMODULE module) {
  std::vector<PiplResourceName> names;
  SetLastError(ERROR_SUCCESS);
  if (!EnumResourceNamesW(module, L"PiPL", &collect_pipl_resource,
                          reinterpret_cast<LONG_PTR>(&names))) {
    const DWORD error = GetLastError();
    if (error != ERROR_RESOURCE_TYPE_NOT_FOUND && error != ERROR_RESOURCE_NAME_NOT_FOUND)
      return {PiplPluginKind::Invalid, {}};
  }
  if (names.empty()) return {PiplPluginKind::Missing, {}};
  PiplEntrypoint selected;
  bool selected_effect = false;
  bool saw_aegp = false;
  for (const auto& name : names) {
    LPCWSTR resource_name = name.integer ? MAKEINTRESOURCEW(name.id) : name.text.c_str();
    std::vector<WORD> languages;
    SetLastError(ERROR_SUCCESS);
    if (!EnumResourceLanguagesW(module, L"PiPL", resource_name,
                                &collect_pipl_language,
                                reinterpret_cast<LONG_PTR>(&languages)) ||
        languages.size() != 1)
      return {PiplPluginKind::Invalid, {}};
    HRSRC resource = FindResourceExW(module, L"PiPL", resource_name, languages[0]);
    if (!resource) return {PiplPluginKind::Invalid, {}};
    const DWORD size = SizeofResource(module, resource);
    HGLOBAL loaded = LoadResource(module, resource);
    const auto* bytes = loaded ? static_cast<const unsigned char*>(LockResource(loaded)) : nullptr;
    PiplEntrypoint current = parse_pipl_entrypoint(bytes, size);
    if (current.kind == PiplPluginKind::Invalid) return current;
    if (current.kind == PiplPluginKind::Aegp) saw_aegp = true;
    if (current.kind == PiplPluginKind::Effect) {
      if (selected_effect) return {PiplPluginKind::Invalid, {}};
      selected = std::move(current);
      selected_effect = true;
    }
  }
  if (selected_effect && saw_aegp) return {PiplPluginKind::Invalid, {}};
  if (selected_effect) return selected;
  if (saw_aegp) return {PiplPluginKind::Aegp, {}};
  return {PiplPluginKind::Unknown, {}};
}

// Adobe's PluginData ABI is intentionally reproduced as a small clean-room
// boundary here instead of including the redistributable SDK header.  The
// worker only needs the opaque pointer, callback layouts, and the documented
// entrypoint names to discover an Effect when no PiPL resource is present.
using PluginDataOpaque = void;
using PluginDataCallback2 = int32_t(__cdecl*)(
    PluginDataOpaque*, const unsigned char*, const unsigned char*,
    const unsigned char*, const unsigned char*, int32_t, int32_t, int32_t,
    int32_t, const unsigned char*);
using PluginDataCallback1 = int32_t(__cdecl*)(
    PluginDataOpaque*, const unsigned char*, const unsigned char*,
    const unsigned char*, const unsigned char*, int32_t, int32_t, int32_t,
    int32_t);
using PluginDataEntry2 = int32_t(__cdecl*)(
    PluginDataOpaque*, PluginDataCallback2, void*, const char*, const char*);
using PluginDataEntry1 = int32_t(__cdecl*)(
    PluginDataOpaque*, PluginDataCallback1, void*, const char*, const char*);

constexpr std::size_t kPluginDataNameBytes = 256;
constexpr std::size_t kPluginDataCategoryBytes = 256;
constexpr std::size_t kPluginDataEntryBytes = 128;
constexpr std::size_t kPluginDataSupportUrlBytes = 1024;
constexpr std::size_t kMaxPluginDataRegistrations = 64;
constexpr int32_t kPluginDataRejected = 3;  // A_Err_PARAMETER
constexpr int32_t kPluginDataException = 512;
constexpr int32_t kPluginDataReservedInfo = 8;
constexpr int32_t kPluginDataApiMajor = 13;
// Bundled AE 2025 effects register api 13.29 (observed across the whole
// bundled corpus via the #326 probe): Adobe ships them built against a newer
// internal SDK than the public 25.2 headers (13.28).
constexpr int32_t kPluginDataApiMinor = 29;

template <std::size_t Capacity>
struct BoundedPluginDataText {
  std::array<char, Capacity + 1> text{};
  std::size_t length{};
  bool readable{};
  bool terminated{};
  bool safe_bytes{};
};

template <std::size_t Capacity>
BoundedPluginDataText<Capacity> copy_bounded_plugin_data_text(
    const unsigned char* source) noexcept {
  BoundedPluginDataText<Capacity> copy;
  copy.safe_bytes = true;
  if (!source) return copy;
  __try {
    for (; copy.length < Capacity; ++copy.length) {
      const unsigned char value = source[copy.length];
      if (value == '\0') {
        copy.terminated = true;
        break;
      }
      // Metadata is an opaque byte string in the PluginData ABI.  Preserve
      // bounded/NUL-terminated copying and reject C0 controls and DEL, but do
      // not reject valid non-ASCII localized names, categories, or URLs.
      if (value < 0x20 || value == 0x7f) copy.safe_bytes = false;
      copy.text[copy.length] = static_cast<char>(value);
    }
    copy.readable = true;
  } __except (EXCEPTION_EXECUTE_HANDLER) {
    copy.readable = false;
  }
  copy.text[copy.length] = '\0';
  return copy;
}

struct PluginDataRegistration {
  std::array<char, kPluginDataNameBytes + 1> name{};
  std::array<char, kPluginDataNameBytes + 1> match_name{};
  std::array<char, kPluginDataCategoryBytes + 1> category{};
  std::array<char, kPluginDataEntryBytes + 1> entrypoint{};
  std::array<char, kPluginDataSupportUrlBytes + 1> support_url{};
  std::size_t name_length{};
  std::size_t match_name_length{};
  std::size_t category_length{};
  std::size_t entrypoint_length{};
  std::size_t support_url_length{};
  int32_t kind{};
  int32_t api_major{};
  int32_t api_minor{};
  int32_t reserved_info{};
  bool support_url_present{};
  bool valid{};
};

struct PluginDataContext {
  uint32_t callback_count{};
  uint32_t exception_code{};
  bool invalid{};
  std::array<PluginDataRegistration, kMaxPluginDataRegistrations> registrations{};
};

PluginDataContext g_plugin_data_inventory;
std::size_t g_selected_plugin_data_registration{};
bool g_plugin_data_inventory_present{};
bool g_plugin_data_selector_present{};
std::size_t g_plugin_data_selector_index{};
std::string g_plugin_data_selector_match;

}  // namespace

bool capture_plugin_data_selector(void*, const wchar_t* value) {
  if (!value) return false;
  const std::wstring text(value);
  if (text.compare(0, 3, L"v1|") != 0) return false;
  const std::size_t separator = text.find(L'|', 3);
  if (separator == std::wstring::npos || separator == 3) return false;
  std::size_t index = 0;
  for (std::size_t cursor = 3; cursor < separator; ++cursor) {
    if (text[cursor] < L'0' || text[cursor] > L'9') return false;
    index = index * 10 + static_cast<std::size_t>(text[cursor] - L'0');
    if (index >= kMaxPluginDataRegistrations) return false;
  }
  const std::size_t hex_length = text.size() - separator - 1;
  if (hex_length == 0 || hex_length > kPluginDataNameBytes * 2 ||
      hex_length % 2 != 0)
    return false;
  std::string match;
  match.reserve(hex_length / 2);
  const auto nibble = [](wchar_t ch) -> int {
    if (ch >= L'0' && ch <= L'9') return ch - L'0';
    if (ch >= L'a' && ch <= L'f') return ch - L'a' + 10;
    return -1;
  };
  for (std::size_t cursor = separator + 1; cursor < text.size(); cursor += 2) {
    const int high = nibble(text[cursor]);
    const int low = nibble(text[cursor + 1]);
    if (high < 0 || low < 0) return false;
    const char decoded = static_cast<char>((high << 4) | low);
    const auto byte = static_cast<unsigned char>(decoded);
    if (byte < 0x20 || byte == 0x7f) return false;
    match.push_back(decoded);
  }
  g_plugin_data_selector_present = true;
  g_plugin_data_selector_index = index;
  g_plugin_data_selector_match = std::move(match);
  return true;
}

namespace {

std::string plugin_data_hex(const char* bytes, std::size_t length) {
  static constexpr char digits[] = "0123456789abcdef";
  std::string encoded;
  encoded.reserve(length * 2);
  for (std::size_t index = 0; index < length; ++index) {
    const auto value = static_cast<unsigned char>(bytes[index]);
    encoded.push_back(digits[value >> 4]);
    encoded.push_back(digits[value & 0x0f]);
  }
  return encoded;
}

}  // namespace

std::string plugin_data_inventory_report_json() {
  if (!g_plugin_data_inventory_present) return ",\"plugin_data\":null";
  std::ostringstream report;
  report << ",\"plugin_data\":{\"selected_index\":"
         << g_selected_plugin_data_registration << ",\"registrations\":[";
  for (std::size_t index = 0;
       index < g_plugin_data_inventory.callback_count; ++index) {
    if (index) report << ',';
    const auto& registration = g_plugin_data_inventory.registrations[index];
    report << "{\"index\":" << index
           << ",\"name_hex\":\""
           << plugin_data_hex(registration.name.data(), registration.name_length)
           << "\",\"match_name_hex\":\""
           << plugin_data_hex(registration.match_name.data(),
                              registration.match_name_length)
           << "\",\"category_hex\":\""
           << plugin_data_hex(registration.category.data(),
                              registration.category_length)
           << "\",\"entrypoint\":\"" << registration.entrypoint.data()
           << "\"}";
  }
  report << "]}";
  return report.str();
}

namespace {

bool valid_plugin_data_export_name(const BoundedPluginDataText<kPluginDataEntryBytes>& text) {
  if (!text.readable || !text.terminated || !text.safe_bytes || text.length == 0 ||
      text.length > 127) return false;
  if (!(text.text[0] == '_' || (text.text[0] >= 'A' && text.text[0] <= 'Z') ||
        (text.text[0] >= 'a' && text.text[0] <= 'z')))
    return false;
  for (std::size_t index = 1; index < text.length; ++index) {
    const char value = text.text[index];
    if (!(value == '_' || (value >= 'A' && value <= 'Z') ||
          (value >= 'a' && value <= 'z') || (value >= '0' && value <= '9')))
      return false;
  }
  return true;
}

bool plugin_data_effect_kind(int32_t kind) {
  // Use the same compiler literal as the SDK's PF_REGISTER_EFFECT_EXT2 macro.
  return kind == static_cast<int32_t>('eFKT');
}

template <std::size_t Capacity>
bool valid_plugin_data_text(const BoundedPluginDataText<Capacity>& text,
                            bool required) {
  return text.readable && text.terminated && text.safe_bytes &&
      (!required || text.length != 0);
}

int32_t record_plugin_data_registration(
    PluginDataContext* context, const unsigned char* name,
    const unsigned char* match_name, const unsigned char* category,
    const unsigned char* entrypoint, int32_t kind, int32_t api_major,
    int32_t api_minor, int32_t reserved_info,
    const unsigned char* support_url) noexcept {
  if (!context) return kPluginDataRejected;
  if (context->callback_count >= kMaxPluginDataRegistrations) {
    context->invalid = true;
    return kPluginDataRejected;
  }
  const auto name_copy = copy_bounded_plugin_data_text<kPluginDataNameBytes>(name);
  const auto match_copy =
      copy_bounded_plugin_data_text<kPluginDataNameBytes>(match_name);
  const auto category_copy =
      copy_bounded_plugin_data_text<kPluginDataCategoryBytes>(category);
  const auto entry_copy =
      copy_bounded_plugin_data_text<kPluginDataEntryBytes>(entrypoint);
  const auto support_copy =
      copy_bounded_plugin_data_text<kPluginDataSupportUrlBytes>(support_url);
  const bool support_valid = !support_url ||
      valid_plugin_data_text(support_copy, false);
  if (!valid_plugin_data_text(name_copy, true) ||
      !valid_plugin_data_text(match_copy, true) ||
      !valid_plugin_data_text(category_copy, true) ||
      !valid_plugin_data_export_name(entry_copy) || !support_valid ||
      !plugin_data_effect_kind(kind) || api_major <= 0 ||
      api_major > kPluginDataApiMajor || api_minor < 0 ||
      (api_major == kPluginDataApiMajor && api_minor > kPluginDataApiMinor)) {
    // reserved_info is deliberately not validated: in the wild it is a
    // plugin-defined opaque value (0/1/8/9 observed across the bundled
    // corpus), not the SDK sample's AE_RESERVED_INFO constant (#326).
    context->invalid = true;
    return kPluginDataRejected;
  }
  for (std::size_t index = 0; index < context->callback_count; ++index) {
    const auto& existing = context->registrations[index];
    // The launch selector is {registration index, exact match name}. Two
    // registrations with the same match bytes could swap positions without a
    // stale selector noticing, so the match identity must be unique by itself.
    if (existing.match_name_length == match_copy.length &&
        std::memcmp(existing.match_name.data(), match_copy.text.data(),
                    match_copy.length) == 0) {
      context->invalid = true;
      return kPluginDataRejected;
    }
  }
  auto& registration = context->registrations[context->callback_count++];
  std::copy_n(name_copy.text.data(), name_copy.length + 1,
              registration.name.data());
  std::copy_n(match_copy.text.data(), match_copy.length + 1,
              registration.match_name.data());
  std::copy_n(category_copy.text.data(), category_copy.length + 1,
              registration.category.data());
  std::copy_n(entry_copy.text.data(), entry_copy.length + 1,
              registration.entrypoint.data());
  if (support_url) {
    std::copy_n(support_copy.text.data(), support_copy.length + 1,
                registration.support_url.data());
    registration.support_url_present = true;
  }
  registration.name_length = name_copy.length;
  registration.match_name_length = match_copy.length;
  registration.category_length = category_copy.length;
  registration.entrypoint_length = entry_copy.length;
  registration.support_url_length = support_copy.length;
  registration.kind = kind;
  registration.api_major = api_major;
  registration.api_minor = api_minor;
  registration.reserved_info = reserved_info;
  registration.valid = true;
  return 0;
}

int32_t __cdecl plugin_data_callback2(
    PluginDataOpaque* in_ptr, const unsigned char* name,
    const unsigned char* match_name, const unsigned char* category,
    const unsigned char* entrypoint, int32_t kind, int32_t api_major,
    int32_t api_minor, int32_t reserved_info,
    const unsigned char* support_url) noexcept {
  return record_plugin_data_registration(
      static_cast<PluginDataContext*>(in_ptr), name, match_name, category,
      entrypoint, kind, api_major, api_minor, reserved_info, support_url);
}

int32_t __cdecl plugin_data_callback1(
    PluginDataOpaque* in_ptr, const unsigned char* name,
    const unsigned char* match_name, const unsigned char* category,
    const unsigned char* entrypoint, int32_t kind, int32_t api_major,
    int32_t api_minor, int32_t reserved_info) noexcept {
  return record_plugin_data_registration(
      static_cast<PluginDataContext*>(in_ptr), name, match_name, category,
      entrypoint, kind, api_major, api_minor, reserved_info, nullptr);
}

int plugin_data_exception_filter(EXCEPTION_POINTERS* information,
                                 uint32_t* exception_code) {
  if (exception_code && information && information->ExceptionRecord)
    *exception_code = information->ExceptionRecord->ExceptionCode;
  return EXCEPTION_EXECUTE_HANDLER;
}

int32_t invoke_plugin_data_entry2_seh(PluginDataEntry2 entry,
                                      PluginDataContext* context) {
  if (!entry || !context) return kPluginDataRejected;
  int32_t result = kPluginDataRejected;
  __try {
    result = entry(context, &plugin_data_callback2, &g_basic_suite,
                   "AEXCompat", "2025");
  } __except(plugin_data_exception_filter(GetExceptionInformation(),
                                           &context->exception_code)) {
    result = kPluginDataException;
  }
  return result;
}

int32_t invoke_plugin_data_entry1_seh(PluginDataEntry1 entry,
                                      PluginDataContext* context) {
  if (!entry || !context) return kPluginDataRejected;
  int32_t result = kPluginDataRejected;
  __try {
    result = entry(context, &plugin_data_callback1, &g_basic_suite,
                   "AEXCompat", "2025");
  } __except(plugin_data_exception_filter(GetExceptionInformation(),
                                           &context->exception_code)) {
    result = kPluginDataException;
  }
  return result;
}

PiplEntrypoint resolve_plugin_data_entrypoints(PluginDataEntry2 entry2,
                                               PluginDataEntry1 entry1,
                                               std::size_t registration_index = 0,
                                               const char* expected_match_name = nullptr) {
  if (!entry2 && !entry1) return {PiplPluginKind::Unknown, {}};
  PluginDataContext context;
  const int32_t result = entry2
      ? invoke_plugin_data_entry2_seh(entry2, &context)
      : invoke_plugin_data_entry1_seh(entry1, &context);
  if (result != 0 || context.exception_code != 0 || context.invalid ||
      context.callback_count == 0 ||
      registration_index >= context.callback_count ||
      !context.registrations[registration_index].valid)
    return {PiplPluginKind::Unknown, {}};
  const auto& registration = context.registrations[registration_index];
  if ((expected_match_name == nullptr && registration_index != 0) ||
      (expected_match_name != nullptr &&
       (std::strlen(expected_match_name) != registration.match_name_length ||
        std::memcmp(expected_match_name, registration.match_name.data(),
                    registration.match_name_length) != 0)))
    return {PiplPluginKind::Unknown, {}};
  g_plugin_data_inventory = context;
  g_selected_plugin_data_registration = registration_index;
  g_plugin_data_inventory_present = true;
  return {PiplPluginKind::Effect,
          std::string(registration.entrypoint.data(),
                      registration.entrypoint_length)};
}

PiplEntrypoint discover_plugin_data_entrypoint(HMODULE module) {
  if (!module) return {PiplPluginKind::Unknown, {}};
  // PluginDataEntryFunction3 is the entry the AE 2026 bundle ships (VR*,
  // Fast_Blur, Sharpen; issue #326). It is absent from the public 25.2 header,
  // but a live probe (tools/aex_plugindata_probe.py) confirmed it takes the
  // same (opaque, callback, SPBasic, host, version) entry signature and drives
  // the v2 registration callback with identical argument layout - name,
  // match_name, category, entrypoint, kind, api, reserved, support_url all
  // arrive intact - so it resolves through the same v2 path. Preferred over
  // v2 over v1. That callback layout is confirmed by the live probe across the
  // whole AE2026 bundle; were some other build's v3 to drive a wider or
  // narrower callback, record_plugin_data_registration bounds-checks every
  // field and returns Unknown, so the worst case stays fail-closed (never a
  // false Effect verdict, never a crash past the v2 SEH guard below).
  const auto entry3 = reinterpret_cast<PluginDataEntry2>(
      GetProcAddress(module, "PluginDataEntryFunction3"));
  const auto entry2 = entry3 ? entry3 : reinterpret_cast<PluginDataEntry2>(
      GetProcAddress(module, "PluginDataEntryFunction2"));
  const auto entry1 = reinterpret_cast<PluginDataEntry1>(
      GetProcAddress(module, "PluginDataEntryFunction"));
  return resolve_plugin_data_entrypoints(entry2, entry1);
}

}  // namespace

PiplEntrypoint discover_effect_entrypoint(HMODULE module) {
  g_plugin_data_inventory = {};
  g_selected_plugin_data_registration = 0;
  g_plugin_data_inventory_present = false;
  PiplEntrypoint entrypoint = discover_pipl_entrypoint(module);
  if (entrypoint.kind == PiplPluginKind::Missing) {
    const auto entry3 = reinterpret_cast<PluginDataEntry2>(
        GetProcAddress(module, "PluginDataEntryFunction3"));
    const auto entry2 = entry3 ? entry3 : reinterpret_cast<PluginDataEntry2>(
        GetProcAddress(module, "PluginDataEntryFunction2"));
    const auto entry1 = reinterpret_cast<PluginDataEntry1>(
        GetProcAddress(module, "PluginDataEntryFunction"));
    entrypoint = resolve_plugin_data_entrypoints(
        entry2, entry1,
        g_plugin_data_selector_present ? g_plugin_data_selector_index : 0,
        g_plugin_data_selector_present ? g_plugin_data_selector_match.c_str()
                                       : nullptr);
  } else if (g_plugin_data_selector_present) {
    return {PiplPluginKind::Unknown, {}};
  }
  return entrypoint;
}

namespace {

int32_t __cdecl synthetic_plugin_data_entry2(
    PluginDataOpaque* in_ptr, PluginDataCallback2 callback, void* basic_suite,
    const char* host, const char* version) {
  if (!callback || !basic_suite || !host || !version ||
      std::strcmp(host, "AEXCompat") != 0 || std::strcmp(version, "2025") != 0)
    return kPluginDataRejected;
  return callback(in_ptr,
      reinterpret_cast<const unsigned char*>("Synthetic Effect"),
      reinterpret_cast<const unsigned char*>("AEXCompat Synthetic"),
      reinterpret_cast<const unsigned char*>("AEXCompat Tests"),
      reinterpret_cast<const unsigned char*>("entryPointFunc"),
      static_cast<int32_t>('eFKT'), kPluginDataApiMajor, kPluginDataApiMinor,
      kPluginDataReservedInfo,
      reinterpret_cast<const unsigned char*>("https://example.invalid"));
}

// A multi-effect v2/v3 bundle (the Fast_Blur shape, issue #326): two
// registrations in one entry, the first the effect the module is discovered
// as. This pins the shared resolution path that a v3 bundle flows through
// (multi-registration → first entrypoint); the v3 export lookup itself is a
// GetProcAddress name a unit test cannot reach, so it is covered by the
// render sweep, not here.
int32_t __cdecl synthetic_plugin_data_entry_multi(
    PluginDataOpaque* in_ptr, PluginDataCallback2 callback, void* basic_suite,
    const char* host, const char* version) {
  if (!callback || !basic_suite || !host || !version ||
      std::strcmp(host, "AEXCompat") != 0 || std::strcmp(version, "2025") != 0)
    return kPluginDataRejected;
  const int32_t first = callback(in_ptr,
      reinterpret_cast<const unsigned char*>("Primary Effect"),
      reinterpret_cast<const unsigned char*>("AEXCompat Primary"),
      reinterpret_cast<const unsigned char*>("AEXCompat Tests"),
      reinterpret_cast<const unsigned char*>("EffectMainExtra"),
      static_cast<int32_t>('eFKT'), kPluginDataApiMajor, kPluginDataApiMinor,
      kPluginDataReservedInfo,
      reinterpret_cast<const unsigned char*>("https://example.invalid"));
  if (first != 0) return first;
  return callback(in_ptr,
      reinterpret_cast<const unsigned char*>("Secondary Effect"),
      reinterpret_cast<const unsigned char*>("AEXCompat Secondary"),
      reinterpret_cast<const unsigned char*>("AEXCompat Tests"),
      reinterpret_cast<const unsigned char*>("EffectMainExtra2"),
      static_cast<int32_t>('eFKT'), kPluginDataApiMajor, kPluginDataApiMinor,
      kPluginDataReservedInfo,
      reinterpret_cast<const unsigned char*>("https://example.invalid"));
}

int32_t __cdecl synthetic_plugin_data_entry1(
    PluginDataOpaque* in_ptr, PluginDataCallback1 callback, void* basic_suite,
    const char* host, const char* version) {
  if (!callback || !basic_suite || !host || !version ||
      std::strcmp(host, "AEXCompat") != 0 || std::strcmp(version, "2025") != 0)
    return kPluginDataRejected;
  return callback(in_ptr,
      reinterpret_cast<const unsigned char*>("Synthetic v1 Effect"),
      reinterpret_cast<const unsigned char*>("AEXCompat Synthetic v1"),
      reinterpret_cast<const unsigned char*>("AEXCompat Tests"),
      reinterpret_cast<const unsigned char*>("EffectMain"),
      static_cast<int32_t>('eFKT'), kPluginDataApiMajor, kPluginDataApiMinor,
      kPluginDataReservedInfo);
}

}  // namespace

bool verify_plugin_data_entrypoint() {
  const auto v2 = resolve_plugin_data_entrypoints(&synthetic_plugin_data_entry2,
                                                  &synthetic_plugin_data_entry1);
  if (v2.kind != PiplPluginKind::Effect || v2.symbol != "entryPointFunc")
    return false;
  const auto v1 = resolve_plugin_data_entrypoints(nullptr,
                                                  &synthetic_plugin_data_entry1);
  if (v1.kind != PiplPluginKind::Effect || v1.symbol != "EffectMain")
    return false;
  // A multi-effect bundle defaults to its first registration, while an explicit
  // selector must match both the bounded index and the exact match name. The
  // pair prevents a stale cache from silently selecting a different effect
  // after the bundle changes registration order.
  const auto multi = resolve_plugin_data_entrypoints(
      &synthetic_plugin_data_entry_multi, nullptr);
  if (multi.kind != PiplPluginKind::Effect || multi.symbol != "EffectMainExtra")
    return false;
  const auto secondary = resolve_plugin_data_entrypoints(
      &synthetic_plugin_data_entry_multi, nullptr, 1, "AEXCompat Secondary");
  if (secondary.kind != PiplPluginKind::Effect ||
      secondary.symbol != "EffectMainExtra2" ||
      resolve_plugin_data_entrypoints(&synthetic_plugin_data_entry_multi, nullptr,
                                      1, "AEXCompat Primary")
              .kind != PiplPluginKind::Unknown ||
      resolve_plugin_data_entrypoints(&synthetic_plugin_data_entry_multi, nullptr,
                                      1)
              .kind != PiplPluginKind::Unknown)
    return false;
  PluginDataContext registrations;
  if (plugin_data_callback1(
          &registrations, reinterpret_cast<const unsigned char*>("Name"),
          reinterpret_cast<const unsigned char*>("Match"),
          reinterpret_cast<const unsigned char*>("Category"),
          reinterpret_cast<const unsigned char*>("EffectMain"),
          static_cast<int32_t>('eFKT'), kPluginDataApiMajor,
          kPluginDataApiMinor, kPluginDataReservedInfo) != 0 ||
      plugin_data_callback1(
          &registrations, reinterpret_cast<const unsigned char*>("Name2"),
          reinterpret_cast<const unsigned char*>("Match2"),
          reinterpret_cast<const unsigned char*>("Category2"),
          reinterpret_cast<const unsigned char*>("EffectMain2"),
          static_cast<int32_t>('eFKT'), kPluginDataApiMajor,
          kPluginDataApiMinor, kPluginDataReservedInfo) != 0 ||
      registrations.callback_count != 2 ||
      std::string(registrations.registrations[0].name.data(),
                  registrations.registrations[0].name_length) != "Name" ||
      std::string(registrations.registrations[1].name.data(),
                  registrations.registrations[1].name_length) != "Name2")
    return false;
  PluginDataContext duplicate;
  if (plugin_data_callback1(
          &duplicate, reinterpret_cast<const unsigned char*>("Name"),
          reinterpret_cast<const unsigned char*>("Match"),
          reinterpret_cast<const unsigned char*>("Category"),
          reinterpret_cast<const unsigned char*>("EffectMain"),
          static_cast<int32_t>('eFKT'), kPluginDataApiMajor,
          kPluginDataApiMinor, kPluginDataReservedInfo) != 0 ||
      plugin_data_callback1(
          &duplicate, reinterpret_cast<const unsigned char*>("Other Name"),
          reinterpret_cast<const unsigned char*>("Match"),
          reinterpret_cast<const unsigned char*>("Other Category"),
          reinterpret_cast<const unsigned char*>("EffectMainOther"),
          static_cast<int32_t>('eFKT'), kPluginDataApiMajor,
          kPluginDataApiMinor, kPluginDataReservedInfo) == 0 ||
      !duplicate.invalid)
    return false;
  PluginDataContext overflow;
  for (std::size_t index = 0; index < kMaxPluginDataRegistrations; ++index) {
    const std::string name = "Name" + std::to_string(index);
    const std::string match = "Match" + std::to_string(index);
    const std::string entrypoint = "EffectMain" + std::to_string(index);
    if (plugin_data_callback1(
            &overflow,
            reinterpret_cast<const unsigned char*>(name.c_str()),
            reinterpret_cast<const unsigned char*>(match.c_str()),
            reinterpret_cast<const unsigned char*>("Category"),
            reinterpret_cast<const unsigned char*>(entrypoint.c_str()),
            static_cast<int32_t>('eFKT'), kPluginDataApiMajor,
            kPluginDataApiMinor, kPluginDataReservedInfo) != 0)
      return false;
  }
  if (plugin_data_callback1(
          &overflow, reinterpret_cast<const unsigned char*>("Overflow"),
          reinterpret_cast<const unsigned char*>("Overflow Match"),
          reinterpret_cast<const unsigned char*>("Category"),
          reinterpret_cast<const unsigned char*>("OverflowMain"),
          static_cast<int32_t>('eFKT'), kPluginDataApiMajor,
          kPluginDataApiMinor, kPluginDataReservedInfo) == 0 ||
      !overflow.invalid ||
      overflow.callback_count != kMaxPluginDataRegistrations)
    return false;
  PluginDataContext localized;
  const unsigned char localized_name[] = {0xe3, 0x83, 0x86, 0x00};
  const unsigned char localized_match[] = {0xe3, 0x82, 0xb9, 0x00};
  const unsigned char localized_category[] = {0xe3, 0x83, 0x88, 0x00};
  const unsigned char localized_url[] = {0x68, 0x74, 0x74, 0x70, 0x73,
                                          0x3a, 0x2f, 0x2f, 0xe3, 0x00};
  if (plugin_data_callback2(
          &localized, localized_name, localized_match, localized_category,
          reinterpret_cast<const unsigned char*>("EffectMain"),
          static_cast<int32_t>('eFKT'), kPluginDataApiMajor,
          kPluginDataApiMinor, kPluginDataReservedInfo, localized_url) != 0 ||
      !localized.registrations[0].valid ||
      !localized.registrations[0].support_url_present)
    return false;
  g_plugin_data_inventory = registrations;
  g_plugin_data_inventory_present = true;
  g_selected_plugin_data_registration = 1;
  const std::string inventory = plugin_data_inventory_report_json();
  if (inventory.find("\"selected_index\":1") == std::string::npos ||
      inventory.find("\"match_name_hex\":\"4d6174636832\"") ==
          std::string::npos ||
      inventory.find("\"entrypoint\":\"EffectMain2\"") ==
          std::string::npos ||
      !capture_plugin_data_selector(nullptr, L"v1|1|4d6174636832") ||
      g_plugin_data_selector_index != 1 ||
      g_plugin_data_selector_match != "Match2" ||
      capture_plugin_data_selector(nullptr, L"v1|64|4d6174636832") ||
      capture_plugin_data_selector(nullptr, L"v1|1|4D6174636832") ||
      capture_plugin_data_selector(nullptr, L"v1|1|00"))
    return false;
  PluginDataContext invalid_pointer;
  return plugin_data_callback1(
      &invalid_pointer, reinterpret_cast<const unsigned char*>(1),
      reinterpret_cast<const unsigned char*>("Match"),
      reinterpret_cast<const unsigned char*>("Category"),
      reinterpret_cast<const unsigned char*>("EffectMain"),
      static_cast<int32_t>('eFKT'), kPluginDataApiMajor,
      kPluginDataApiMinor, kPluginDataReservedInfo) != 0;
}

void reset_plugin_data_selector() {
  g_plugin_data_selector_present = false;
  g_plugin_data_selector_index = 0;
  g_plugin_data_selector_match.clear();
}

namespace {

void append_pipl_u32(std::vector<unsigned char>& bytes, uint32_t value) {
  for (unsigned shift = 0; shift < 32; shift += 8)
    bytes.push_back(static_cast<unsigned char>(value >> shift));
}

void append_pipl_property(std::vector<unsigned char>& bytes, const char (&key)[5],
                          const std::vector<unsigned char>& data) {
  bytes.insert(bytes.end(), {'M', 'I', 'B', '8'});
  bytes.insert(bytes.end(), key, key + 4);
  append_pipl_u32(bytes, 0);
  append_pipl_u32(bytes, static_cast<uint32_t>(data.size()));
  bytes.insert(bytes.end(), data.begin(), data.end());
  while ((bytes.size() - 10) % 4 != 0) bytes.push_back(0);
}

std::vector<unsigned char> synthetic_pipl(
    const std::array<unsigned char, 4>& kind, const std::string& symbol) {
  std::vector<unsigned char> bytes{1, 0, 0, 0, 0, 0, 2, 0, 0, 0};
  append_pipl_property(
      bytes, "dnik", std::vector<unsigned char>(kind.begin(), kind.end()));
  std::vector<unsigned char> code(symbol.begin(), symbol.end());
  code.push_back(0);
  append_pipl_property(bytes, "4668", code);
  return bytes;
}

}  // namespace

bool verify_pipl_entrypoint_parser() {
  if (std::string(unresolved_entrypoint_plugin_kind(PiplPluginKind::Aegp)) !=
          "aegp_candidate" ||
      std::string(unresolved_entrypoint_plugin_kind(PiplPluginKind::Invalid)) !=
          "invalid_pipl" ||
      std::string(unresolved_entrypoint_plugin_kind(PiplPluginKind::Effect)) !=
          "unknown_no_effect_entrypoint" ||
      unresolved_entrypoint_report_json(PiplPluginKind::Aegp) !=
          "{\"plugin_kind\":\"aegp_candidate\"}" ||
      unresolved_entrypoint_report_json(PiplPluginKind::Unknown) !=
          "{\"plugin_kind\":\"unknown_no_effect_entrypoint\"}")
    return false;
  const auto effect = synthetic_pipl({'T', 'K', 'F', 'e'}, "entryPointFunc");
  const auto parsed_effect = parse_pipl_entrypoint(effect.data(), effect.size());
  if (parsed_effect.kind != PiplPluginKind::Effect ||
      parsed_effect.symbol != "entryPointFunc") return false;
  const auto aegp = synthetic_pipl({'x', 'g', 'E', 'A'}, "EntryPointFunc");
  if (parse_pipl_entrypoint(aegp.data(), aegp.size()).kind != PiplPluginKind::Aegp)
    return false;
  auto invalid_symbol = synthetic_pipl({'T', 'K', 'F', 'e'}, "bad-name");
  if (parse_pipl_entrypoint(invalid_symbol.data(), invalid_symbol.size()).kind !=
      PiplPluginKind::Invalid) return false;
  auto truncated = effect;
  truncated.pop_back();
  if (parse_pipl_entrypoint(truncated.data(), truncated.size()).kind !=
      PiplPluginKind::Invalid) return false;
  auto hostile_length = effect;
  std::fill(hostile_length.begin() + 22, hostile_length.begin() + 26, 0xff);
  if (parse_pipl_entrypoint(hostile_length.data(), hostile_length.size()).kind !=
      PiplPluginKind::Invalid) return false;
  auto terminal_reserved = effect;
  append_pipl_property(terminal_reserved, "DRea", {0, 0, 0, 0});
  const auto reserved_parsed =
      parse_pipl_entrypoint(terminal_reserved.data(), terminal_reserved.size());
  if (reserved_parsed.kind != PiplPluginKind::Effect ||
      reserved_parsed.symbol != "entryPointFunc") return false;
  auto nonzero_terminal_reserved = terminal_reserved;
  nonzero_terminal_reserved.back() = 1;
  if (parse_pipl_entrypoint(nonzero_terminal_reserved.data(),
                            nonzero_terminal_reserved.size()).kind !=
      PiplPluginKind::Invalid) return false;
  auto duplicate_terminal_reserved = terminal_reserved;
  append_pipl_property(duplicate_terminal_reserved, "DRea", {0, 0, 0, 0});
  if (parse_pipl_entrypoint(duplicate_terminal_reserved.data(),
                            duplicate_terminal_reserved.size()).kind !=
      PiplPluginKind::Invalid) return false;
  auto unrelated_terminal_property = effect;
  append_pipl_property(unrelated_terminal_property, "eman", {0, 0, 0, 0});
  if (parse_pipl_entrypoint(unrelated_terminal_property.data(),
                            unrelated_terminal_property.size()).kind !=
      PiplPluginKind::Invalid) return false;
  auto match_name_length_drift = effect;
  match_name_length_drift[6] = 4;
  const std::size_t match_name_offset = match_name_length_drift.size();
  append_pipl_property(
      match_name_length_drift, "ANMe",
      {16, 'B', 'C', 'C', '3', 'O', 'p', 't', 'i', 'c', 'a', 'l', ' ',
       'F', 'l', 'o', 'w', 0, 0, 0});
  std::fill(match_name_length_drift.begin() + match_name_offset + 12,
            match_name_length_drift.begin() + match_name_offset + 16, 0);
  match_name_length_drift[match_name_offset + 12] = 28;
  append_pipl_property(match_name_length_drift, "LFea", {8, 0, 0, 0});
  append_pipl_property(match_name_length_drift, "DRea", {0, 0, 0, 0});
  const auto drift_parsed = parse_pipl_entrypoint(
      match_name_length_drift.data(), match_name_length_drift.size());
  if (drift_parsed.kind != PiplPluginKind::Effect ||
      drift_parsed.symbol != "entryPointFunc") return false;
  auto wrong_reserved_info = match_name_length_drift;
  wrong_reserved_info[wrong_reserved_info.size() - 24] = 9;
  if (parse_pipl_entrypoint(wrong_reserved_info.data(),
                            wrong_reserved_info.size()).kind !=
      PiplPluginKind::Invalid) return false;
  auto wrong_length_drift = match_name_length_drift;
  wrong_length_drift[match_name_offset + 12] = 24;
  if (parse_pipl_entrypoint(wrong_length_drift.data(),
                            wrong_length_drift.size()).kind !=
      PiplPluginKind::Invalid) return false;
  auto vendor_private_duplicate = effect;
  vendor_private_duplicate[6] = 3;
  const std::size_t private_offset = vendor_private_duplicate.size();
  append_pipl_property(vendor_private_duplicate, "4668", {'O', 't', 'h', 'e', 'r', 0});
  std::copy_n("VEND", 4, vendor_private_duplicate.begin() + private_offset);
  const auto private_parsed = parse_pipl_entrypoint(
      vendor_private_duplicate.data(), vendor_private_duplicate.size());
  return private_parsed.kind == PiplPluginKind::Effect &&
      private_parsed.symbol == "entryPointFunc";
}

}  // namespace aexcompat::l2_detail
