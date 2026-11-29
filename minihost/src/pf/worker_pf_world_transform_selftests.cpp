#include "worker_pf_world_transform_selftests.hpp"
#include "worker_pf_world_transform_runtime.hpp"

#include "worker_pf_copy_oracle_fixtures.hpp"
#include "worker_pf_suites_internal.hpp"
#include "worker_world_registry.hpp"
#include "worker_world_safety.hpp"

#include <algorithm>
#include <array>
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <iostream>
#include <sstream>
#include <string>
#include <thread>
#include <type_traits>
#include <vector>

namespace aexcompat::pf_world_transform {
namespace {

using world_safety::DispatchWorldFormat;
using world_safety::DispatchWorldFormatScope;
using world_safety::kEffectWorldSize;

constexpr int32_t kPfErrBadCallbackParam = 516;
constexpr int32_t kPixelFormatArgb32 = 1650946657;
using aexcompat::world_registry::kPixelFormatArgb64;
using aexcompat::world_registry::kPixelFormatArgb128;

constexpr std::size_t kUtilsSize = 552;
constexpr std::size_t kUtilsFill = 72;
constexpr std::size_t kUtilsPremultiply = 96;
constexpr std::size_t kUtilsPremultiplyColor = 104;
constexpr std::size_t kUtilsFill16 = 488;
constexpr std::size_t kUtilsPremultiplyColor16 = 496;

static_assert(kUtilsFill == 9 * sizeof(void*));
static_assert(kUtilsPremultiply == 12 * sizeof(void*));
static_assert(kUtilsPremultiplyColor == 13 * sizeof(void*));
static_assert(kUtilsFill16 == 61 * sizeof(void*));
static_assert(kUtilsPremultiplyColor16 == 62 * sizeof(void*));
static_assert(kUtilsSize == 69 * sizeof(void*));

template <typename T, std::size_t N>
T read(const std::array<std::byte, N>& bytes, std::size_t offset) {
  T value{};
  if (offset > N || sizeof(value) > N - offset) return value;
  std::memcpy(&value, bytes.data() + offset, sizeof(value));
  return value;
}

template <typename T, std::size_t N>
void write(std::array<std::byte, N>& bytes, std::size_t offset, T value) {
  if (offset > N || sizeof(value) > N - offset) return;
  std::memcpy(bytes.data() + offset, &value, sizeof(value));
}

void wire_legacy_fill_matte_callbacks(std::array<std::byte, kUtilsSize>& utils) {
  write(utils, kUtilsFill, &fill_world8);
  write(utils, kUtilsPremultiply, &premultiply_world8);
  write(utils, kUtilsPremultiplyColor, &premultiply_color8);
  write(utils, kUtilsFill16, &fill_world16);
  write(utils, kUtilsPremultiplyColor16, &premultiply_color16);
}

template <typename T, uint32_t Format>
bool verify_transform_reduction() {
  // Four distinct colours, including a transparent coloured pixel. A 3:1
  // reduction must integrate the edge pixels that centre-only filtering misses.
  // Inputs are exactly representable; float expectations use the final rounded
  // analytic value rather than a tolerance.
  constexpr T unit = std::is_same_v<T, float> ? T(1) :
      (sizeof(T) == 1 ? T(192) : T(24576));
  std::array<T, 5 * 4> pixels{{unit,0,0,unit,
      unit/T(2),unit,0,0, 0,unit,unit,0, unit,0,unit,0,
      T(17),T(17),T(17),T(17)}};
  std::array<T, 8> result{};
  LocalEffectWorld source{}, destination{};
  source.data = pixels.data(); source.width = 4; source.height = 1;
  source.rowbytes = static_cast<int32_t>(pixels.size() * sizeof(T));
  destination.data = result.data(); destination.width = 1; destination.height = 1;
  destination.rowbytes = static_cast<int32_t>(result.size() * sizeof(T));
  std::array<std::byte, 12> composite{};
  composite[8] = std::byte{255};
  const uint16_t opacity16 = 32768;
  std::memcpy(composite.data() + 10, &opacity16, sizeof(opacity16));
  const auto original = pixels;
  const auto run = [&](std::array<double, 9> matrix, uint32_t mode,
                       std::array<T, 4> expected, int quality = 1) {
    DispatchWorldFormatScope formats;
    if (!formats.register_world(&source, Format) ||
        !formats.register_world(&destination, Format)) return false;
    result.fill(T(17));
    const int32_t err = transform_world(&source, quality, mode, 0, &source,
        composite.data(), nullptr, matrix.data(), 1, 0, nullptr, &destination);
    return err == 0 && std::equal(expected.begin(), expected.end(), result.begin()) &&
        std::all_of(result.begin() + 4, result.end(), [](T x) { return x == T(17); }) &&
        pixels == original;
  };
  // Average alpha=unit/2; straight RGB=(unit/3,0,2*unit/3).
  // For float these divisions round once at the callback's final store.
  if (!run({3,0,0, 0,1,0, 0,0,1}, 1,
           {unit/T(2),unit/T(3),0,T(double(unit)*2.0/3.0)}) ||
      !run({3,0,0, 0,1,0, 0,0,1}, 0,
           {unit/T(2),T(double(unit)*2.0/3.0),unit/T(3),unit/T(3)}) ||
      !run({-3,0,0, 0,1,0, 3,0,1}, 1,
           {unit/T(2),unit/T(3),0,T(double(unit)*2.0/3.0)}) ||
      !run({3,0,0, 0,1,0, .5,0,1}, 1,
           {unit/T(2),unit/T(3),unit/T(3),unit/T(3)})) return false;
  // The same footprint with a vertical source exercises the other axis.
  source.width = 1; source.height = 4;
  source.rowbytes = static_cast<int32_t>(4 * sizeof(T));
  const bool vertical = run({1,0,0, 0,3,0, 0,.5,1}, 1,
      {unit/T(2),unit/T(3),unit/T(3),unit/T(3)});
  source.width = 4; source.height = 1;
  source.rowbytes = static_cast<int32_t>(pixels.size() * sizeof(T));
  if (!vertical) return false;
  // Transparent border is part of the denominator (no edge renormalization).
  if (!run({2,0,0, 0,1,0, -1,0,1}, 0, {unit/T(2),0,0,unit/T(2)}) ||
      !run({3,0,0, 0,1,0, 1e100,0,1}, 0, {0,0,0,0}) ||
      !run({3,0,0, 0,1,0, 0,0,1}, 1, {unit/T(2),unit,0,0}, 0)) return false;
  return true;
}

}  // namespace

bool verify_legacy_fill_matte_callbacks() {
  std::array<std::byte, kUtilsSize> utils{};
  wire_legacy_fill_matte_callbacks(utils);
  using Fill8 = int32_t(__cdecl*)(void*, const void*, const LegacyRect*, void*);
  using Fill16 = int32_t(__cdecl*)(void*, const void*, const LegacyRect*, void*);
  using Premultiply = int32_t(__cdecl*)(void*, int32_t, void*);
  using PremultiplyColor = int32_t(__cdecl*)(void*, void*, const void*, int32_t, void*);
  const auto fill8 = read<Fill8>(utils, kUtilsFill);
  const auto fill16 = read<Fill16>(utils, kUtilsFill16);
  const auto premultiply = read<Premultiply>(utils, kUtilsPremultiply);
  const auto premultiply8 = read<PremultiplyColor>(utils, kUtilsPremultiplyColor);
  const auto premultiply16 = read<PremultiplyColor>(utils, kUtilsPremultiplyColor16);
  if (fill8 != &fill_world8 || fill16 != &fill_world16 ||
      premultiply != &premultiply_world8 || premultiply8 != &premultiply_color8 ||
      premultiply16 != &premultiply_color16) return false;

  const char* active_format = detail::pixel_format();
  if (!active_format) return false;
  const std::string saved_format = active_format;
  if (!detail::set_pixel_format("argb8")) return false;
  std::array<uint8_t, 24> guarded8{};
  guarded8.fill(0xa5);
  LocalEffectWorld world8{};
  world8.data = guarded8.data() + 4;
  world8.rowbytes = 8;
  world8.width = 2;
  world8.height = 2;
  const std::array<uint8_t, 4> color8{{255, 10, 20, 30}};
  const LegacyRect one_pixel{1, 0, 2, 1};
  bool ok = fill8(nullptr, color8.data(), &one_pixel, &world8) == 0 &&
      std::all_of(guarded8.begin(), guarded8.begin() + 4,
                  [](uint8_t value) { return value == 0xa5; }) &&
      std::all_of(guarded8.end() - 4, guarded8.end(),
                  [](uint8_t value) { return value == 0xa5; }) &&
      std::memcmp(guarded8.data() + 8, color8.data(), color8.size()) == 0;
  const auto before_error = guarded8;
  LegacyRect invalid_rect{0, 0, 3, 1};
  ok = ok && fill8(nullptr, color8.data(), &invalid_rect, &world8) ==
          kPfErrBadCallbackParam &&
      guarded8 == before_error &&
      fill8(nullptr, color8.data(), nullptr, nullptr) == kPfErrBadCallbackParam;

  std::array<uint8_t, 32> guarded16{};
  guarded16.fill(0x5a);
  LocalEffectWorld world16{};
  world16.world_flags = 1;
  world16.data = guarded16.data() + 8;
  world16.rowbytes = 16;
  world16.width = 2;
  world16.height = 1;
  const std::array<uint16_t, 4> color16{{32768, 1024, 2048, 4096}};
  ok = ok && fill16(nullptr, color16.data(), nullptr, &world16) == 0 &&
      std::memcmp(guarded16.data() + 8, color16.data(), sizeof(color16)) == 0 &&
      std::memcmp(guarded16.data() + 16, color16.data(), sizeof(color16)) == 0 &&
      std::all_of(guarded16.begin(), guarded16.begin() + 8,
                  [](uint8_t value) { return value == 0x5a; }) &&
      std::all_of(guarded16.end() - 8, guarded16.end(),
                  [](uint8_t value) { return value == 0x5a; });
  ok = ok && premultiply(nullptr, 1, &world8) == 0 &&
      premultiply8(nullptr, nullptr, color8.data(), 1, &world8) ==
          kPfErrBadCallbackParam &&
      premultiply16(nullptr, &world16, nullptr, 1, &world16) ==
          kPfErrBadCallbackParam;
  // AE flags must determine unregistered view depth independently of the
  // session. Use an offset, padded view of registered storage: the strict
  // registry must keep refusing it, while legacy fill writes only its pixels.
  for (const char* session : {"argb8", "argb16", "argb32f"}) {
    ok = detail::set_pixel_format(session) && ok;
    for (int bytes : {4, 8, 16}) {
      const int32_t format = bytes == 4 ? kPixelFormatArgb32 :
          (bytes == 8 ? kPixelFormatArgb64 : kPixelFormatArgb128);
      const int32_t flags = bytes == 4 ? 0 : (bytes == 8 ? 0x01000001 : 0x02000000);
      std::array<unsigned char, 192> storage;
      storage.fill(0xa5);
      LocalEffectWorld parent{};
      parent.world_flags = flags;
      parent.data = storage.data();
      parent.width = 4; parent.height = 3; parent.rowbytes = 4 * bytes;
      DispatchWorldFormatScope scope;
      ok = scope.register_world(&parent, format) && ok;
      LocalEffectWorld view = parent;
      view.data = storage.data() + 5 * bytes;
      view.width = 2; view.height = 2;
      DispatchWorldFormat unresolved{};
      ok = !detail::resolve_dispatch_world_format(&view, unresolved) && ok;
      const std::array<float, 4> color{1.0f, 0.5f, 0.25f, 0.0f};
      const std::array<uint8_t, 4> expected8{255, 128, 64, 0};
      const std::array<uint16_t, 4> expected16{32768, 16384, 8192, 0};
      const void* expected = bytes == 4 ? static_cast<const void*>(expected8.data()) :
          (bytes == 8 ? static_cast<const void*>(expected16.data()) : color.data());
      auto wanted = storage;
      for (int y = 0; y < 2; ++y)
        for (int x = 0; x < 2; ++x)
          std::memcpy(wanted.data() + (5 + y * 4 + x) * bytes, expected, bytes);
      ok = fill_world_float(nullptr, color.data(), nullptr, &view) == 0 && ok;
      ok = storage == wanted && ok;
      // Opaque premultiply preserves the same exact samples and red zones.
      ok = premultiply_world8(nullptr, 1, &view) == 0 && storage == wanted && ok;
      // Float's clear DEEP bit must not make the typed 8/16-bit fallback
      // accept it. Conflicting DEEP/float flags cannot select a depth either.
      if (bytes == 16) {
        unsigned char* ignored_pixels{};
        int32_t ignored_stride{}, ignored_width{}, ignored_height{};
        for (int wrong_bytes : {4, 8})
          ok = !world_safety::bounded_typed_world(&view, wrong_bytes,
              ignored_pixels, ignored_stride, ignored_width, ignored_height) && ok;
        view.world_flags |= 1;
        ok = fill_world_float(nullptr, color.data(), nullptr, &view) ==
            kPfErrBadCallbackParam && storage == wanted && ok;
        view.world_flags = flags;
      }
      // A known reference with altered geometry remains a refusal.
      const auto before = storage;
      parent.width = 3;
      ok = fill_world_float(nullptr, color.data(), nullptr, &parent) ==
          kPfErrBadCallbackParam && storage == before && ok;
    }
  }
  if (!detail::set_pixel_format(saved_format.c_str())) return false;
  return ok;
}

bool verify_world_transform_convolve() {
  DispatchWorldFormatScope formats;
  std::array<uint8_t, 12> source{{255, 10, 0, 0, 255, 20, 0, 0, 255, 30, 0, 0}};
  std::array<uint8_t, 12> destination{};
  LocalEffectWorld source_world{}, destination_world{};
  source_world.data = source.data();
  source_world.rowbytes = 12;
  source_world.width = 3;
  source_world.height = 1;
  destination_world.data = destination.data();
  destination_world.rowbytes = 12;
  destination_world.width = 3;
  destination_world.height = 1;
  if (!formats.register_world(&source_world, kPixelFormatArgb32) ||
      !formats.register_world(&destination_world, kPixelFormatArgb32))
    return false;
  std::array<uint8_t, 1> kernel{{255}};
  constexpr uint32_t flags = (1u << 1) | (1u << 3);  // normalized, byte kernel
  const auto run = [&](const LegacyRect& area) {
    return convolve_world(nullptr, &source_world, &area, flags, 1, kernel.data(),
                          kernel.data(), kernel.data(), kernel.data(),
                          &destination_world);
  };
  const LegacyRect partial{-4, 0, 2, 1};
  destination.fill(0x5a);
  if (run(partial) != 0 || destination[1] != 10 || destination[5] != 20 ||
      destination[9] != 0x5a)
    return false;
  const LegacyRect oversized{-4, -3, 9, 7};
  destination.fill(0);
  if (run(oversized) != 0 || destination != source) return false;
  const LegacyRect outside{4, 0, 8, 1};
  destination.fill(0x5a);
  const auto sentinel = destination;
  if (run(outside) != 0 || destination != sentinel) return false;
  const LegacyRect inverted{2, 1, 1, 0};
  if (run(inverted) != 0 || destination != sentinel) return false;
  std::array<uint8_t, 1> zero_kernel{};
  if (convolve_world(nullptr, &source_world, &outside, flags, 1, zero_kernel.data(),
                     zero_kernel.data(), zero_kernel.data(), zero_kernel.data(),
                     &destination_world) != kPfErrBadCallbackParam)
    return false;
  return convolve_world(nullptr, &source_world, &oversized, flags, 0, kernel.data(),
                        kernel.data(), kernel.data(), kernel.data(),
                        &destination_world) == kPfErrBadCallbackParam;
}

bool verify_world_transform_blend() {
  DispatchWorldFormatScope formats;
  std::array<uint8_t, 8> first{{255,10,20,30, 128,40,50,60}};
  std::array<uint8_t, 8> second{{0,110,120,130, 64,140,150,160}};
  std::array<uint8_t, 8> destination{};
  LocalEffectWorld first_world{}, second_world{}, destination_world{};
  auto initialize = [](LocalEffectWorld& world, void* data) {
    world.data=data; world.rowbytes=8; world.width=2; world.height=1;
  };
  initialize(first_world, first.data()); initialize(second_world, second.data());
  initialize(destination_world, destination.data());
  if (!formats.register_world(&first_world, kPixelFormatArgb32) ||
      !formats.register_world(&second_world, kPixelFormatArgb32) ||
      !formats.register_world(&destination_world, kPixelFormatArgb32) ||
      blend_world(nullptr, &first_world, &second_world, 32768, &destination_world) != 0)
    return false;
  const std::array<uint8_t, 8> expected{{128,60,70,80, 96,90,100,110}};
  if (destination != expected) return false;
  first = {{255,10,20,30, 128,40,50,60}};
  if (blend_world(nullptr, &first_world, &second_world, 32768, &first_world) != 0 ||
      first != expected) return false;
  first = {{255,10,20,30, 128,40,50,60}};
  second = {{0,110,120,130, 64,140,150,160}};
  return blend_world(nullptr, &first_world, &second_world, 32768, &second_world) == 0 &&
      second == expected;
}

bool verify_copy_cpu_oracle() {
  for (const auto& cell : copy_oracle::cells()) {
    const int component = cell.depth / 8, pixel = component * 4;
    const int src_stride = cell.sw * pixel + 28,
              dst_stride = cell.dw * pixel + 28;
    std::vector<unsigned char> source(src_stride * cell.sh + 32, 0xa5);
    std::vector<unsigned char> destination(dst_stride * cell.dh + 32, 0xa5);
    auto encode = [&](auto& bytes, int stride, int width, const auto& words) {
      for (size_t i = 0; i < words.size(); ++i) {
        const size_t y = i / (width * 4), x = i % (width * 4);
        const uint32_t value = words[i];
        std::memcpy(bytes.data() + 16 + y * stride + x * component, &value,
                    component);
      }
    };
    encode(source, src_stride, cell.sw, cell.source);
    encode(destination, dst_stride, cell.dw, cell.destination);
    LocalEffectWorld sw{}, dw{};
    sw.data = source.data() + 16;
    sw.rowbytes = src_stride;
    sw.width = cell.sw;
    sw.height = cell.sh;
    dw.data = destination.data() + 16;
    dw.rowbytes = dst_stride;
    dw.width = cell.dw;
    dw.height = cell.dh;
    sw.world_flags = dw.world_flags = cell.depth == 16   ? 1
                                      : cell.depth == 32 ? 0x02000000
                                                         : 0;
    DispatchWorldFormatScope formats;
    const int format = cell.depth == 8    ? kPixelFormatArgb32
                       : cell.depth == 16 ? kPixelFormatArgb64
                                          : kPixelFormatArgb128;
    if (!formats.register_world(&sw, format) ||
        !formats.register_world(&dw, format))
      return false;
    auto* target = cell.alias ? &sw : &dw;
    const auto copy = cell.quality == 0 ? &private_copy_world_nearest
                      : cell.mode == 0 || cell.mode == 2
                          ? &private_copy_world_premultiplied
                          : &private_copy_world_area8;
    const auto before_source = source, before_destination = destination;
    // A registered operand mutated after admission must still fail closed on
    // every COPY route and depth, without touching either allocation.
    ++sw.height;
    const auto malformed = copy(nullptr, &sw, target, nullptr, nullptr);
    --sw.height;
    if (malformed != kPfErrBadCallbackParam || source != before_source ||
        destination != before_destination)
      return false;
    if (copy(nullptr, &sw, target, cell.has_sr ? &cell.sr : nullptr,
             cell.has_dr ? &cell.dr : nullptr))
      return false;
    auto expected_source = before_source,
         expected_destination = before_destination;
    encode(expected_source, src_stride, cell.sw, cell.source_after);
    if (!cell.alias)
      encode(expected_destination, dst_stride, cell.dw, cell.destination_after);
    if (source != expected_source || destination != expected_destination) {
      std::cerr << "COPY oracle mismatch depth=" << cell.depth
                << " q=" << cell.quality << " mode=" << cell.mode
                << " pattern=" << cell.pattern << " scenario=" << cell.scenario
                << "\n";
      return false;
    }
  }
  return true;
}

bool verify_bad_callback_param_contract() {
  if (fill_world8(nullptr, nullptr, nullptr, nullptr) != kPfErrBadCallbackParam ||
      blend_world(nullptr, nullptr, nullptr, -1, nullptr) != kPfErrBadCallbackParam ||
      transform_world(nullptr, 0, 0, 0, nullptr, nullptr, nullptr, nullptr, 1, 0,
                      nullptr, nullptr) != kPfErrBadCallbackParam ||
      copy_world8(nullptr, nullptr, nullptr, nullptr, nullptr) != kPfErrBadCallbackParam)
    return false;

  DispatchWorldFormatScope formats;
  std::array<uint8_t, 4> source_pixels{255, 1, 2, 3};
  std::array<uint8_t, 4> destination_pixels{4, 5, 6, 7};
  const auto destination_before = destination_pixels;
  LocalEffectWorld source{}, destination{};
  source.data = source_pixels.data();
  source.rowbytes = 4;
  source.width = 1;
  source.height = 1;
  destination.data = destination_pixels.data();
  destination.rowbytes = 4;
  destination.width = 1;
  destination.height = 1;
  if (!formats.register_world(&source, kPixelFormatArgb32) ||
      !formats.register_world(&destination, kPixelFormatArgb32))
    return false;
  detail::set_fail_next_allocation_for_self_test(true);
  const int32_t allocation_result =
      copy_world8(nullptr, &source, &destination, nullptr, nullptr);
  detail::set_fail_next_allocation_for_self_test(false);
  return allocation_result == 4 && destination_pixels == destination_before;
}

// What PF_COPY does with a rectangle that does not fit its world. AE clips such
// a rectangle and copies the overlap; this host refused it, which ended a frame
// for an effect splitting a stereo pair (issue #962). Clipping has to keep the
// correspondence between the two rectangles, so the cases below check where the
// pixels land and not only that the call succeeded - clipping each rectangle on
// its own passes a "did it return 0" test while copying to the wrong column.
bool verify_copy_world_clipping() {
  DispatchWorldFormatScope formats;
  constexpr int32_t kWide = 4, kNarrow = 2, kRows = 1;
  // Distinct per column so a shifted copy is visible: 10, 20, 30, 40 in red.
  std::array<uint8_t, kWide * 4> source_pixels{};
  for (int32_t column = 0; column < kWide; ++column) {
    source_pixels[static_cast<std::size_t>(column) * 4] = 255;
    source_pixels[static_cast<std::size_t>(column) * 4 + 1] =
        static_cast<uint8_t>((column + 1) * 10);
  }
  std::array<uint8_t, kNarrow * 4> destination_pixels{};
  LocalEffectWorld source{}, destination{};
  source.data = source_pixels.data();
  source.rowbytes = kWide * 4;
  source.width = kWide;
  source.height = kRows;
  destination.data = destination_pixels.data();
  destination.rowbytes = kNarrow * 4;
  destination.width = kNarrow;
  destination.height = kRows;
  if (!formats.register_world(&source, kPixelFormatArgb32) ||
      !formats.register_world(&destination, kPixelFormatArgb32))
    return false;
  const auto red = [&](int32_t column) {
    return destination_pixels[static_cast<std::size_t>(column) * 4 + 1];
  };

  // The stereo case: the right half of a wide source into a narrow
  // destination. Refused before, and the two source columns have to land in
  // destination order.
  const LegacyRect right_half{kNarrow, 0, kWide, kRows};
  const LegacyRect whole_destination{0, 0, kNarrow, kRows};
  bool ok = copy_world8(nullptr, &source, &destination, &right_half,
                        &whole_destination) == 0 &&
      red(0) == 30 && red(1) == 40;

  // A leading edge outside its world. The pair shifts together: the copy maps
  // source (left + i) to destination (left + i), so trimming the destination's
  // out-of-world first column trims the source's first column with it, and
  // source column 1 lands at destination column 0. Clipping the two rectangles
  // on their own instead would put source column 0 there - a copy shifted by
  // one, returning success.
  destination_pixels.fill(0);
  const LegacyRect from_origin{0, 0, kWide, kRows};
  const LegacyRect one_left{-1, 0, kNarrow - 1, kRows};
  ok = copy_world8(nullptr, &source, &destination, &from_origin, &one_left) == 0 &&
      red(0) == 20 && red(1) == 0 && ok;

  // Wholly outside, and inverted: a copy of nothing, and nothing written.
  destination_pixels.fill(0);
  const LegacyRect past_the_end{kWide + 8, 0, kWide + 16, kRows};
  const LegacyRect inverted{2, 0, 1, kRows};
  ok = copy_world8(nullptr, &source, &destination, &past_the_end,
                   &whole_destination) == 0 &&
      copy_world8(nullptr, &source, &destination, &inverted,
                  &whole_destination) == 0 &&
      red(0) == 0 && red(1) == 0 && ok;

  // An extent large enough to overflow 32-bit arithmetic is clipped, not
  // wrapped, and PF_COPY_HQ admits everything PF_COPY does - a plug-in that
  // branches on quality must not get one answer at draft and a refusal at the
  // quality a final renders at.
  destination_pixels.fill(0);
  const LegacyRect enormous{-2147483647 - 1, -2147483647 - 1, 2147483647, 2147483647};
  ok = copy_world8(nullptr, &source, &destination, &enormous, &enormous) == 0 && ok;
  destination_pixels.fill(0);
  ok = copy_world_hq(nullptr, &source, &destination, &right_half,
                     &whole_destination) == 0 &&
      red(0) == 30 && red(1) == 40 && ok;

  // A source world the host never handed out: Wave Warp wraps a scratch row
  // buffer from a locked handle in a stack PF_EffectWorld and copies out of it
  // (issue #1037). Admitted by the declared-stride bounds check with the
  // resolved destination's pixel format, at both quality entry points.
  std::array<uint8_t, kWide * 4> scratch_pixels{};
  for (int32_t column = 0; column < kWide; ++column) {
    scratch_pixels[static_cast<std::size_t>(column) * 4] = 255;
    scratch_pixels[static_cast<std::size_t>(column) * 4 + 1] =
        static_cast<uint8_t>((column + 1) * 11);
  }
  LocalEffectWorld scratch{};
  scratch.data = scratch_pixels.data();
  scratch.rowbytes = kWide * 4;
  scratch.width = kWide;
  scratch.height = kRows;
  destination_pixels.fill(0);
  ok = copy_world8(nullptr, &scratch, &destination, &right_half,
                   &whole_destination) == 0 &&
      red(0) == 33 && red(1) == 44 && ok;
  destination_pixels.fill(0);
  ok = copy_world_hq(nullptr, &scratch, &destination, &right_half,
                     &whole_destination) == 0 &&
      red(0) == 33 && red(1) == 44 && ok;

  // The same latitude on the destination side: a copy into a foreign world
  // lands where the declared geometry says.
  scratch_pixels.fill(0);
  destination_pixels.fill(0);
  const LegacyRect whole_source{0, 0, kNarrow, kRows};
  const LegacyRect scratch_right_half{kNarrow, 0, kWide, kRows};
  ok = copy_world8(nullptr, &source, &destination, &right_half,
                   &whole_destination) == 0 &&
      copy_world8(nullptr, &destination, &scratch, &whole_source,
                  &scratch_right_half) == 0 &&
      scratch_pixels[kNarrow * 4 + 1] == 30 &&
      scratch_pixels[(kNarrow + 1) * 4 + 1] == 40 && ok;

  // With neither side resolved there is no pixel format to anchor on: refused,
  // not guessed.
  LocalEffectWorld second_scratch = scratch;
  std::array<uint8_t, kWide * 4> second_scratch_pixels{};
  second_scratch.data = second_scratch_pixels.data();
  ok = copy_world8(nullptr, &scratch, &second_scratch, nullptr, nullptr) ==
      kPfErrBadCallbackParam && ok;

  // A foreign world whose DEEP flag disagrees with the anchoring format is a
  // misdescribed operand, refused by the same depth check sampling applies.
  LocalEffectWorld deep_scratch = scratch;
  deep_scratch.world_flags = 1;
  ok = copy_world8(nullptr, &deep_scratch, &destination, &right_half,
                   &whole_destination) == kPfErrBadCallbackParam && ok;

  // A registered world whose fields were mutated after registration is the
  // dispatch registry's fail-closed mismatch refusal, and the foreign-operand
  // fallback must not resurrect it: the struct pointer is known, so the
  // mutation stays refused, not admitted at its new declared geometry. The
  // mutation grows `height`, which the declared-stride bounds check alone
  // would accept - this case is what pins the gate, not the bounds.
  const int32_t source_height_before = source.height;
  source.height = kRows + 1;
  ok = copy_world8(nullptr, &source, &destination, nullptr, nullptr) ==
      kPfErrBadCallbackParam && ok;
  source.height = source_height_before;

  // Same refusal when the plug-in re-declares a registered world's pixel base
  // through a fresh struct with a different geometry: the base pointer is
  // known to the registry, so the re-declaration is a mismatch, not a foreign
  // world.
  LocalEffectWorld alias = scratch;
  alias.data = source_pixels.data();
  alias.rowbytes = kWide * 4;
  alias.width = kWide;
  alias.height = kRows + 1;
  ok = copy_world8(nullptr, &alias, &destination, nullptr, nullptr) ==
      kPfErrBadCallbackParam && ok;
  return ok;
}

// The foreign-operand fallback's gate, run by the harness under a
// configuration whose `world_pixels_owned` answers true for everything (a
// stand-in for "this base pointer is a host allocation") and again under a
// null hook: both must refuse the very world the fallback otherwise admits,
// because the gate - not the bounds check - is what keeps host-issued
// allocations under their own registries' fail-closed geometry checks. The
// admitting side of the same world is covered by `verify_copy_world_clipping`.
bool verify_copy_foreign_world_gate() {
  DispatchWorldFormatScope formats;
  constexpr int32_t kWidth = 2;
  std::array<uint8_t, kWidth * 4> source_pixels{{255, 10, 0, 0, 255, 20, 0, 0}};
  std::array<uint8_t, kWidth * 4> destination_pixels{};
  LocalEffectWorld foreign{}, destination{};
  foreign.data = source_pixels.data();
  foreign.rowbytes = kWidth * 4;
  foreign.width = kWidth;
  foreign.height = 1;
  destination.data = destination_pixels.data();
  destination.rowbytes = kWidth * 4;
  destination.width = kWidth;
  destination.height = 1;
  if (!formats.register_world(&destination, kPixelFormatArgb32)) return false;
  return copy_world8(nullptr, &foreign, &destination, nullptr, nullptr) ==
      kPfErrBadCallbackParam &&
      destination_pixels == std::array<uint8_t, kWidth * 4>{};
}

// TRANSFORM_WORLD's half of the shared operand admission (issue #1289), in the
// shape the sweep observed: a small source world laid over a row inside a much
// wider buffer the host never issued (`rowbytes` describes the wide buffer, so
// the declared stride is what bounds every read), warped into a registered
// destination. What is pinned together, because the value of the admission is
// exactly that it stays narrow:
//   * a foreign source is admitted and its pixels land at the declared stride
//     (a packed-stride read would put different values in row 1);
//   * the mirror case, a registered source into a foreign destination - the
//     side the host writes;
//   * both are refused instead when `world_pixels_owned` claims the base is a
//     host allocation, which is the gate that keeps host-issued worlds under
//     their own registry's geometry check (the caller flips the hook, as it
//     does for `verify_copy_foreign_world_gate`);
//   * with neither operand registered there is no pixel format to anchor on and
//     the callback refuses rather than guesses;
//   * and every refusal names the right side, read off the always-on marker.
//     Without that last one the enum that names the side could have its arms
//     swapped and nothing here would notice.
// `admitted` says whether the caller has the gate open or shut.
bool verify_transform_world_foreign_operand(bool admitted) {
  DispatchWorldFormatScope formats;
  // A 2x2 source inside a 26-pixel-wide atlas row: the same "declared stride is
  // far wider than the declared width" shape Particle Playground passes. The
  // expected pixels below only come out if that declared stride is what the
  // read walks, so this pins the bound as well as the admission.
  constexpr int32_t kAtlasWidth = 26;
  constexpr int32_t kSourceWidth = 2, kSourceHeight = 2;
  constexpr int32_t kDestinationWidth = 4, kDestinationHeight = 4;
  using DestinationPixels = std::array<uint8_t, kDestinationWidth * kDestinationHeight * 4>;
  std::vector<uint8_t> atlas(static_cast<std::size_t>(kAtlasWidth) * kSourceHeight * 4, 0);
  for (int32_t y = 0; y < kSourceHeight; ++y) {
    for (int32_t x = 0; x < kSourceWidth; ++x) {
      const std::size_t offset =
          (static_cast<std::size_t>(y) * kAtlasWidth + x) * 4;
      atlas[offset] = 255;
      atlas[offset + 1] = static_cast<uint8_t>((y * kSourceWidth + x + 1) * 10);
    }
  }
  DestinationPixels destination_pixels{};
  LocalEffectWorld source{}, destination{};
  source.data = atlas.data();
  source.rowbytes = kAtlasWidth * 4;
  source.width = kSourceWidth;
  source.height = kSourceHeight;
  destination.data = destination_pixels.data();
  destination.rowbytes = kDestinationWidth * 4;
  destination.width = kDestinationWidth;
  destination.height = kDestinationHeight;
  std::array<std::byte, 12> composite{};
  const int32_t copy_mode = 0;
  const uint8_t opacity = 255;
  const uint16_t opacity16 = 32768;
  std::memcpy(composite.data(), &copy_mode, sizeof(copy_mode));
  std::memcpy(composite.data() + 8, &opacity, sizeof(opacity));
  std::memcpy(composite.data() + 10, &opacity16, sizeof(opacity16));
  const std::array<double, 9> identity{{1,0,0, 0,1,0, 0,0,1}};
  LegacyRect bounds{0, 0, kDestinationWidth, kDestinationHeight};
  // The refusal reason is the point of naming the sides, so the self-test reads
  // the marker rather than only the 516: without this, swapping the source and
  // destination arms of the answer would leave every assertion here passing.
  // The restore is a destructor rather than a statement after the call: if
  // anything below ever throws, leaving `std::cerr` pointing at a destroyed
  // `ostringstream` would turn a throw into corruption somewhere else.
  struct CerrCapture {
    std::ostringstream captured;
    std::streambuf* previous;
    CerrCapture() : previous(std::cerr.rdbuf(captured.rdbuf())) {}
    ~CerrCapture() { std::cerr.rdbuf(previous); }
  };
  const auto call = [&](void* source_world, void* destination_world, std::string& trace) {
    CerrCapture capture;
    const int32_t answer =
        transform_world(&source, 0, 1, 0, source_world, composite.data(), nullptr,
                        identity.data(), 1, 0, &bounds, destination_world);
    trace = capture.captured.str();
    return answer;
  };
  const auto denied_for = [](const std::string& trace, const char* reason) {
    return trace.find(std::string("stage:callback_denied callback=transform_world reason=") +
                      reason) != std::string::npos;
  };

  // Foreign source over the atlas, registered destination.
  if (!formats.register_world(&destination, kPixelFormatArgb32)) return false;
  std::string trace;
  int32_t answer = call(&source, &destination, trace);
  const auto red = [&](int32_t x, int32_t y) {
    return destination_pixels[(static_cast<std::size_t>(y) * kDestinationWidth + x) * 4 + 1];
  };
  if (admitted) {
    // Row 1 of the source is the atlas's second row, not the two pixels after
    // the first two, which is the declared stride doing its job.
    if (answer != 0 || red(0, 0) != 10 || red(1, 0) != 20 || red(0, 1) != 30 ||
        red(1, 1) != 40 || red(2, 0) != 0 || red(0, 2) != 0)
      return false;
  } else {
    if (answer != kPfErrBadCallbackParam || destination_pixels != DestinationPixels{} ||
        !denied_for(trace, "source_world_unresolved"))
      return false;
    // The operand trace is what an investigator greps for when a refusal has to
    // be explained (issue #1289 was unreadable until it existed), so its field
    // names and the geometry it reports are pinned here rather than left to a
    // sweep to discover. The harness turns `AEXCOMPAT_EXTENDED_DIAG` on.
    if (trace.find("extended_diag:operand_world transform_world_source") == std::string::npos ||
        trace.find(" rowbytes=104 width=2 height=2 registry_known=0") == std::string::npos ||
        trace.find("extended_diag:operand_world transform_world_destination") ==
            std::string::npos)
      return false;
  }

  // The mirror case: registered source, foreign destination. This is the side
  // the host writes, and the only path that answers `destination_world_unresolved`.
  DispatchWorldFormatScope inner;
  std::array<uint8_t, kSourceWidth * kSourceHeight * 4> packed_source{};
  for (int32_t index = 0; index < kSourceWidth * kSourceHeight; ++index) {
    packed_source[index * 4] = 255;
    packed_source[index * 4 + 1] = static_cast<uint8_t>((index + 1) * 10);
  }
  LocalEffectWorld registered_source{};
  registered_source.data = packed_source.data();
  registered_source.rowbytes = kSourceWidth * 4;
  registered_source.width = kSourceWidth;
  registered_source.height = kSourceHeight;
  if (!inner.register_world(&registered_source, kPixelFormatArgb32)) return false;
  DestinationPixels foreign_pixels{};
  LocalEffectWorld foreign_destination = destination;
  foreign_destination.reserved_long4 = nullptr;
  foreign_destination.data = foreign_pixels.data();
  answer = call(&registered_source, &foreign_destination, trace);
  if (admitted) {
    const auto foreign_red = [&](int32_t x, int32_t y) {
      return foreign_pixels[(static_cast<std::size_t>(y) * kDestinationWidth + x) * 4 + 1];
    };
    if (answer != 0 || foreign_red(0, 0) != 10 || foreign_red(1, 1) != 40) return false;
  } else {
    if (answer != kPfErrBadCallbackParam || foreign_pixels != DestinationPixels{} ||
        !denied_for(trace, "destination_world_unresolved"))
      return false;
  }

  // Neither operand registered: no pixel format to anchor the fallback on, so
  // the refusal names neither side and nothing is written.
  DestinationPixels spare{};
  LocalEffectWorld unregistered_destination = foreign_destination;
  unregistered_destination.data = spare.data();
  answer = call(&source, &unregistered_destination, trace);
  return answer == kPfErrBadCallbackParam && spare == DestinationPixels{} &&
      denied_for(trace, "both_worlds_unresolved");
}

bool verify_world_transform_affine() {
  if (!verify_transform_reduction<uint8_t, kPixelFormatArgb32>() ||
      !verify_transform_reduction<uint16_t, kPixelFormatArgb64>() ||
      !verify_transform_reduction<float, kPixelFormatArgb128>()) return false;
  DispatchWorldFormatScope formats;
  std::array<uint8_t, 3 * 2 * 4> source_pixels{};
  std::array<uint8_t, 4 * 3 * 4> destination_pixels{};
  LocalEffectWorld source{}, destination{};
  source.data = source_pixels.data(); source.rowbytes = 3 * 4; source.width = 3; source.height = 2;
  destination.data = destination_pixels.data(); destination.rowbytes = 4 * 4;
  destination.width = 4; destination.height = 3;
  for (int index = 0; index < 6; ++index) {
    source_pixels[index * 4] = 255;
    source_pixels[index * 4 + 1] = static_cast<uint8_t>((index + 1) * 10);
  }
  if (!formats.register_world(&source, kPixelFormatArgb32) ||
      !formats.register_world(&destination, kPixelFormatArgb32)) return false;
  std::array<std::byte, 12> composite{};
  const int32_t copy = 0; const uint8_t opacity = 255; const uint16_t opacity16 = 32768;
  std::memcpy(composite.data(), &copy, sizeof(copy));
  std::memcpy(composite.data() + 8, &opacity, sizeof(opacity));
  std::memcpy(composite.data() + 10, &opacity16, sizeof(opacity16));
  LegacyRect bounds{0, 0, 4, 3};
  const std::array<double, 9> source_to_destination{{1,0,0, 0,1,0, 1,1,1}};
  if (transform_world(&source, 0, 1, 0, &source, composite.data(), nullptr,
                      source_to_destination.data(), 1, 1, &bounds, &destination) != 0)
    return false;
  const auto red = [&](int x, int y) { return destination_pixels[(y * 4 + x) * 4 + 1]; };
  if (red(1,1) != 10 || red(2,1) != 20 || red(3,1) != 30 ||
      red(1,2) != 40 || red(2,2) != 50 || red(3,2) != 60 || red(0,0) != 0) return false;
  // The destination rect is an absolute write area. Clip it to the world
  // without rebasing matrix coordinates, and treat an empty intersection as a
  // successful no-op.
  const std::array<double, 9> identity{{1,0,0, 0,1,0, 0,0,1}};
  LegacyRect partial{-5, 0, 2, 1};
  destination_pixels.fill(0x5a);
  if (transform_world(&source, 0, 1, 0, &source, composite.data(), nullptr,
                      identity.data(), 1, 0, &partial, &destination) != 0 ||
      red(0, 0) != 10 || red(1, 0) != 20 || red(2, 0) != 0x5a ||
      red(0, 1) != 0x5a)
    return false;
  const LegacyRect outside{6, 0, 9, 1};
  const auto sentinel = destination_pixels;
  if (transform_world(&source, 0, 1, 0, &source, composite.data(), nullptr,
                      identity.data(), 1, 0, &outside, &destination) != 0 ||
      destination_pixels != sentinel)
    return false;
  const LegacyRect inverted{3, 2, 1, 0};
  if (transform_world(&source, 0, 1, 0, &source, composite.data(), nullptr,
                      identity.data(), 1, 0, &inverted, &destination) != 0 ||
      destination_pixels != sentinel)
    return false;
  // ARGB8 does not consume opacity16, whereas both deep-color paths do.
  const uint16_t garbage_opacity16 = 59342;
  std::memcpy(composite.data() + 10, &garbage_opacity16, sizeof(garbage_opacity16));
  destination_pixels.fill(0);
  if (transform_world(&source, 0, 1, 0, &source, composite.data(), nullptr,
                      identity.data(), 1, 0, &bounds, &destination) != 0 ||
      red(0,0) != 10) return false;
  std::array<uint16_t, 4> source64{{32768, 1000, 2000, 3000}};
  std::array<uint16_t, 4> destination64{{123, 456, 789, 1011}};
  const auto destination64_before = destination64;
  LocalEffectWorld world64_source{}, world64_destination{};
  world64_source.data = source64.data(); world64_source.rowbytes = 8;
  world64_source.width = 1; world64_source.height = 1;
  world64_destination.data = destination64.data(); world64_destination.rowbytes = 8;
  world64_destination.width = 1; world64_destination.height = 1;
  std::array<float, 4> source128{{1.0f, 0.25f, 0.5f, 0.75f}};
  std::array<float, 4> destination128{{0.1f, 0.2f, 0.3f, 0.4f}};
  const auto destination128_before = destination128;
  LocalEffectWorld world128_source{}, world128_destination{};
  world128_source.data = source128.data(); world128_source.rowbytes = 16;
  world128_source.width = 1; world128_source.height = 1;
  world128_destination.data = destination128.data(); world128_destination.rowbytes = 16;
  world128_destination.width = 1; world128_destination.height = 1;
  const LegacyRect one_pixel{0, 0, 1, 1};
  if (!formats.register_world(&world64_source, kPixelFormatArgb64) ||
      !formats.register_world(&world64_destination, kPixelFormatArgb64) ||
      !formats.register_world(&world128_source, kPixelFormatArgb128) ||
      !formats.register_world(&world128_destination, kPixelFormatArgb128) ||
      transform_world(&world64_source, 0, 1, 0, &world64_source, composite.data(), nullptr,
                      identity.data(), 1, 0, &one_pixel, &world64_destination) !=
          kPfErrBadCallbackParam || destination64 != destination64_before ||
      transform_world(&world128_source, 0, 1, 0, &world128_source, composite.data(), nullptr,
                      identity.data(), 1, 0, &one_pixel, &world128_destination) !=
          kPfErrBadCallbackParam || destination128 != destination128_before) return false;
  std::memcpy(composite.data() + 10, &opacity16, sizeof(opacity16));
  destination_pixels.fill(0);
  const std::array<double, 9> destination_to_source{{1,0,0, 0,1,0, -1,-1,1}};
  if (transform_world(&source, 0, 1, 0, &source, composite.data(), nullptr,
                      destination_to_source.data(), 1, 0, &bounds, &destination) != 0 ||
      red(1,1) != 10 || red(3,2) != 60) return false;
  destination_pixels.fill(0);
  const std::array<double, 9> scale{{2,0,0, 0,2,0, 0,0,1}};
  if (transform_world(&source, 0, 1, 0, &source, composite.data(), nullptr,
                      scale.data(), 1, 1, &bounds, &destination) != 0 ||
      red(0,0) != 10 || red(1,0) != 10 || red(2,0) != 20 || red(3,0) != 20 ||
      red(0,1) != 10 || red(1,1) != 10 || red(2,1) != 20 || red(3,1) != 20 ||
      red(0,2) != 40 || red(1,2) != 40 || red(2,2) != 50 || red(3,2) != 50) return false;
  destination_pixels.fill(0);
  std::array<uint8_t, 3 * 2 * 4> mask_pixels{};
  for (int y = 0; y < 2; ++y) {
    mask_pixels[(y * 3) * 4] = 0;
    mask_pixels[(y * 3 + 1) * 4] = 128;
    mask_pixels[(y * 3 + 2) * 4] = 255;
  }
  std::array<std::byte, kEffectWorldSize + 12> mask{};
  void* mask_data = mask_pixels.data();
  const int32_t mask_rowbytes = 12, mask_width = 3, mask_height = 2;
  std::memcpy(mask.data() + 24, &mask_data, sizeof(mask_data));
  std::memcpy(mask.data() + 32, &mask_rowbytes, sizeof(mask_rowbytes));
  std::memcpy(mask.data() + 36, &mask_width, sizeof(mask_width));
  std::memcpy(mask.data() + 40, &mask_height, sizeof(mask_height));
  if (transform_world(&source, 0, 1, 0, &source, composite.data(), mask.data(),
                      identity.data(), 1, 1, &bounds, &destination) != 0 ||
      red(0,0) != 0 || red(1,0) != 10 || red(2,0) != 30 ||
      red(0,1) != 0 || red(1,1) != 25 || red(2,1) != 60) return false;
  const auto before_invalid_mask = destination_pixels;
  const uint32_t invalid_mask_flags = 4;
  std::memcpy(mask.data() + kEffectWorldSize + 8, &invalid_mask_flags,
              sizeof(invalid_mask_flags));
  if (transform_world(&source, 0, 1, 0, &source, composite.data(), mask.data(),
                      identity.data(), 1, 1, &bounds, &destination) !=
          kPfErrBadCallbackParam || destination_pixels != before_invalid_mask) return false;
  destination_pixels.fill(0);
  const std::array<double, 9> projective_destination_to_source{{
      1,0,0.25, 0,1,0, 0,0,1}};
  if (transform_world(&source, 0, 1, 0, &source, composite.data(), nullptr,
                      projective_destination_to_source.data(), 1, 0, &bounds,
                      &destination) != 0 || red(0,0) != 10 || red(1,0) != 20 ||
      red(2,0) != 20 || red(3,0) != 20) return false;
  const auto direct_projective_result = destination_pixels;
  destination_pixels.fill(0);
  const std::array<double, 9> projective_source_to_destination{{
      1,0,-0.25, 0,1,0, 0,0,1}};
  if (transform_world(&source, 0, 1, 0, &source, composite.data(), nullptr,
                      projective_source_to_destination.data(), 1, 1, &bounds,
                      &destination) != 0 || destination_pixels != direct_projective_result)
    return false;
  return true;
}

bool verify_world_transform_transfer_mask() {
  DispatchWorldFormatScope formats;
  std::array<uint8_t, 12> source_pixels{255, 200, 0, 0, 255, 200, 0, 0,
                                         255, 200, 0, 0};
  std::array<uint8_t, 12> destination_pixels{};
  std::array<uint8_t, 12> mask_pixels{0, 0, 0, 0, 128, 128, 128, 128,
                                      255, 255, 255, 255};
  LocalEffectWorld source{}, destination{};
  source.data = source_pixels.data(); source.rowbytes = 12; source.width = 3; source.height = 1;
  destination.data = destination_pixels.data(); destination.rowbytes = 12;
  destination.width = 3; destination.height = 1;
  if (!formats.register_world(&source, kPixelFormatArgb32) ||
      !formats.register_world(&destination, kPixelFormatArgb32)) return false;
  std::array<std::byte, kEffectWorldSize + 12> mask{};
  void* mask_data = mask_pixels.data();
  const int32_t mask_rowbytes = 12, mask_width = 3, mask_height = 1;
  std::memcpy(mask.data() + 24, &mask_data, sizeof(mask_data));
  std::memcpy(mask.data() + 32, &mask_rowbytes, sizeof(mask_rowbytes));
  std::memcpy(mask.data() + 36, &mask_width, sizeof(mask_width));
  std::memcpy(mask.data() + 40, &mask_height, sizeof(mask_height));
  std::array<std::byte, 12> composite{};
  const int32_t in_front = 2;
  const uint8_t opacity = 255;
  const uint16_t opacity16 = 32768;
  std::memcpy(composite.data(), &in_front, sizeof(in_front));
  std::memcpy(composite.data() + 8, &opacity, sizeof(opacity));
  std::memcpy(composite.data() + 10, &opacity16, sizeof(opacity16));
  LegacyRect bounds{0, 0, 3, 1};
  auto run = [&] {
    return transfer_rect(&source, 0, 0, 0, &bounds, &source, composite.data(), mask.data(),
                         0, 0, &destination);
  };
  if (run() != 0 || destination_pixels[1] != 0 || destination_pixels[5] != 100 ||
      destination_pixels[9] != 200 || destination_pixels[0] != 0 ||
      destination_pixels[4] != 128 || destination_pixels[8] != 255) return false;
  destination_pixels.fill(0);
  uint32_t flags = 1;
  std::memcpy(mask.data() + kEffectWorldSize + 8, &flags, sizeof(flags));
  if (run() != 0 || destination_pixels[1] != 200 || destination_pixels[5] != 100 ||
      destination_pixels[9] != 0) return false;
  destination_pixels.fill(0);
  flags = 2;
  std::memcpy(mask.data() + kEffectWorldSize + 8, &flags, sizeof(flags));
  if (run() != 0 || destination_pixels[1] != 0 || destination_pixels[5] != 100 ||
      destination_pixels[9] != 200) return false;
  destination_pixels.fill(0);
  flags = 0;
  const int32_t offset_x = 1;
  std::memcpy(mask.data() + kEffectWorldSize, &offset_x, sizeof(offset_x));
  if (run() != 0 || destination_pixels[1] != 0 || destination_pixels[5] != 0 ||
      destination_pixels[9] != 100) return false;
  int32_t transfer_mode = 0;
  const uint8_t half_opacity = 128;
  const uint16_t half_opacity16 = 16384;
  std::memcpy(composite.data(), &transfer_mode, sizeof(transfer_mode));
  std::memcpy(composite.data() + 8, &half_opacity, sizeof(half_opacity));
  std::memcpy(composite.data() + 10, &half_opacity16, sizeof(half_opacity16));
  for (std::size_t pixel = 0; pixel < 3; ++pixel) {
    destination_pixels[pixel * 4] = 255;
    destination_pixels[pixel * 4 + 1] = 40;
  }
  if (transfer_rect(&source, 0, 0, 0, &bounds, &source, composite.data(), nullptr,
                    0, 0, &destination) != 0 || destination_pixels[1] != 120 ||
      destination_pixels[5] != 120 || destination_pixels[9] != 120) return false;
  transfer_mode = 1;
  std::memcpy(composite.data(), &transfer_mode, sizeof(transfer_mode));
  std::memcpy(composite.data() + 8, &opacity, sizeof(opacity));
  std::memcpy(composite.data() + 10, &opacity16, sizeof(opacity16));
  for (std::size_t pixel = 0; pixel < 3; ++pixel) {
    destination_pixels[pixel * 4] = 128;
    destination_pixels[pixel * 4 + 1] = 20;
    destination_pixels[pixel * 4 + 2] = 0;
    destination_pixels[pixel * 4 + 3] = 0;
  }
  if (transfer_rect(&source, 0, 0, 0, &bounds, &source, composite.data(), nullptr,
                    0, 0, &destination) != 0 || destination_pixels[0] != 255 ||
      destination_pixels[1] != 120) return false;
  const LegacyRect one_pixel{0, 0, 1, 1};
  const auto verify_mode = [&](int32_t mode, const std::array<uint8_t, 4>& source_pixel,
                               const std::array<uint8_t, 4>& destination_pixel,
                               const std::array<uint8_t, 4>& expected) {
    std::copy(source_pixel.begin(), source_pixel.end(), source_pixels.begin());
    std::copy(destination_pixel.begin(), destination_pixel.end(), destination_pixels.begin());
    std::memcpy(composite.data(), &mode, sizeof(mode));
    std::memcpy(composite.data() + 8, &opacity, sizeof(opacity));
    std::memcpy(composite.data() + 10, &opacity16, sizeof(opacity16));
    return transfer_rect(&source, 0, 0, 0, &one_pixel, &source, composite.data(), nullptr,
                         0, 0, &destination) == 0 &&
        std::equal(expected.begin(), expected.end(), destination_pixels.begin());
  };
  if (!verify_mode(5, {255, 128, 64, 32}, {255, 64, 128, 192},
                   {255, 32, 32, 24}) ||
      !verify_mode(6, {255, 128, 64, 32}, {255, 64, 128, 192},
                   {255, 160, 160, 200}) ||
      !verify_mode(37, {255, 128, 64, 32}, {255, 64, 128, 192},
                   {255, 0, 64, 160}) ||
      !verify_mode(17, {128, 128, 64, 32}, {200, 64, 128, 192},
                   {100, 64, 128, 192})) return false;
  // Issue #1041, both halves of Lightning's frame-ender. First: garbage in
  // the unread 16-bit opacity field must not refuse an 8-bit transfer - the
  // plug-in leaves random values there (measured 36950..59342) and only the
  // runs where the garbage topped 32768 died, which was its #993 wobble.
  const int32_t copy_mode = 0;
  const uint16_t garbage_opacity16 = 59342;
  std::memcpy(composite.data(), &copy_mode, sizeof(copy_mode));
  std::memcpy(composite.data() + 8, &opacity, sizeof(opacity));
  std::memcpy(composite.data() + 10, &garbage_opacity16, sizeof(garbage_opacity16));
  source_pixels = {255, 11, 0, 0, 255, 22, 0, 0, 255, 33, 0, 0};
  destination_pixels.fill(0);
  if (transfer_rect(&source, 0, 0, 0, &one_pixel, &source, composite.data(), nullptr,
                    0, 0, &destination) != 0 ||
      destination_pixels[0] != 255 || destination_pixels[1] != 11) return false;
  // Second: a source rect outside the source world is clipped with its anchor
  // preserved, not refused. The anchor is the requested top-left, so the
  // surviving source pixels land where they correspond (#962): with a rect
  // one column left of the world, source column 0 lands at destination
  // column 1.
  destination_pixels.fill(0);
  const LegacyRect one_left_outside{-1, 0, 2, 1};
  if (transfer_rect(&source, 0, 0, 0, &one_left_outside, &source, composite.data(), nullptr,
                    0, 0, &destination) != 0 ||
      destination_pixels[0] != 0 || destination_pixels[5] != 11 ||
      destination_pixels[9] != 22) return false;
  // Wholly outside: a transfer of nothing, and nothing written.
  destination_pixels.fill(0);
  const LegacyRect past_the_end{5, 0, 9, 1};
  if (transfer_rect(&source, 0, 0, 0, &past_the_end, &source, composite.data(), nullptr,
                    0, 0, &destination) != 0 ||
      destination_pixels != std::array<uint8_t, 12>{}) return false;

  destination_pixels.fill(0x5a);
  flags = 4;
  std::memcpy(mask.data() + kEffectWorldSize + 8, &flags, sizeof(flags));
  const auto before = destination_pixels;
  return run() == kPfErrBadCallbackParam && destination_pixels == before;
}

bool verify_world_transform_composite_rect() {
  DispatchWorldFormatScope dispatch_worlds;
  auto make_world = [&](std::array<std::byte, kEffectWorldSize>& world, unsigned char* pixels,
                       int32_t rowbytes, int32_t width, int32_t height) {
    world.fill(std::byte{});
    std::memcpy(world.data() + 24, &pixels, sizeof(pixels));
    std::memcpy(world.data() + 32, &rowbytes, sizeof(rowbytes));
    std::memcpy(world.data() + 36, &width, sizeof(width));
    std::memcpy(world.data() + 40, &height, sizeof(height));
    dispatch_worlds.register_world(world.data(), kPixelFormatArgb32);
  };
  auto run_pixel_case = [&](int32_t mode, const std::array<uint8_t, 4>& expected) {
    std::array<unsigned char, 4> source{128, 64, 32, 16};
    std::array<unsigned char, 4> destination{64, 20, 10, 5};
    std::array<std::byte, kEffectWorldSize> source_world{}, destination_world{};
    make_world(source_world, source.data(), 4, 1, 1);
    make_world(destination_world, destination.data(), 4, 1, 1);
    LegacyRect rect{0, 0, 1, 1};
    return composite_rect8(&source_world, &rect, 128, &source_world, 0, 0, 0, mode,
                           &destination_world) == 0 && destination == expected;
  };
  if (!run_pixel_case(0, {96, 42, 21, 11}) ||
      !run_pixel_case(1, {112, 44, 22, 11}) ||
      !run_pixel_case(2, {112, 47, 24, 12})) {
    std::cerr << "composite diagnostic: pixel matrix\n";
    return false;
  }
  // Golden byte-identity anchor for every transfer mode transfer_rect serves
  // (issue #1178): the per-pixel blend was extracted into apply_transfer_blend
  // so transform_world can reuse it, and these 39 cases pin transfer_rect's
  // output for one representative pixel/opacity so the extraction cannot drift
  // that widely-used path. Values captured from the pre-extraction build.
  {
    int dummy_effect = 0;
    auto run_transfer_case = [&](int32_t mode, uint32_t mode_flags, uint8_t rgb_only,
                                 const std::array<uint8_t, 4>& expected) {
      std::array<unsigned char, 4> src{128, 64, 32, 16};
      std::array<unsigned char, 4> dst{64, 20, 10, 5};
      std::array<std::byte, kEffectWorldSize> sw{}, dw{};
      make_world(sw, src.data(), 4, 1, 1);
      make_world(dw, dst.data(), 4, 1, 1);
      std::array<std::byte, 12> cm{};
      const uint8_t op8 = 128;
      const uint16_t op16 = 32768;
      std::memcpy(cm.data(), &mode, sizeof(mode));
      std::memcpy(cm.data() + 8, &op8, sizeof(op8));
      std::memcpy(cm.data() + 9, &rgb_only, sizeof(rgb_only));
      std::memcpy(cm.data() + 10, &op16, sizeof(op16));
      LegacyRect r{0, 0, 1, 1};
      return transfer_rect(&dummy_effect, 0, mode_flags, 0, &r, &sw, cm.data(),
                           nullptr, 0, 0, &dw) == 0 &&
             dst == std::array<unsigned char, 4>{expected[0], expected[1],
                                                 expected[2], expected[3]};
    };
    // Three variants pin the extraction across the sub-paths a single flag set
    // would miss (the review of #1178 flagged the coverage gap): normal, the
    // premultiplied-composite branch (mode_flags==1), and the colour-only
    // branch (rgb_only==1). Values captured from the pre-extraction build.
    static constexpr std::array<std::array<uint8_t, 4>, 39> kTransferGoldens{{
        {96, 42, 21, 11},  {112, 44, 22, 11}, {112, 47, 24, 12}, {160, 42, 21, 11},
        {112, 32, 16, 8},  {112, 27, 14, 7},  {112, 32, 16, 8},  {112, 28, 14, 7},
        {112, 28, 14, 7},  {112, 28, 14, 7},  {112, 28, 14, 7},  {112, 31, 16, 8},
        {112, 30, 15, 7},  {112, 28, 14, 7},  {112, 29, 14, 7},  {112, 29, 14, 7},
        {112, 30, 16, 9},  {48, 20, 10, 5},   {37, 20, 10, 5},   {48, 20, 10, 5},
        {59, 20, 10, 5},   {112, 52, 26, 13}, {128, 20, 10, 5},  {112, 29, 14, 7},
        {112, 27, 14, 7},  {112, 32, 16, 8},  {112, 30, 15, 7},  {112, 29, 14, 7},
        {112, 27, 14, 7},  {112, 32, 16, 8},  {112, 16, 0, 0},   {112, 20, 2, 0},
        {112, 27, 14, 7},  {112, 28, 14, 7},  {112, 27, 14, 7},  {112, 31, 16, 8},
        {112, 28, 14, 7},  {112, 24, 12, 6},  {112, 32, 19, 12},
    }};
    // mode_flags==1: the premultiplied-composite branch.
    static constexpr std::array<std::array<uint8_t, 4>, 39> kTransferGoldensPremul{{
        {96, 42, 21, 11},  {112, 39, 19, 10}, {112, 45, 23, 11}, {160, 55, 28, 14},
        {112, 32, 16, 8},  {112, 27, 14, 7},  {112, 32, 16, 8},  {112, 28, 14, 7},
        {112, 28, 14, 7},  {112, 28, 14, 7},  {112, 28, 14, 7},  {112, 31, 16, 8},
        {112, 30, 15, 7},  {112, 28, 14, 7},  {112, 29, 14, 7},  {112, 29, 14, 7},
        {112, 30, 16, 9},  {48, 20, 10, 5},   {37, 20, 10, 5},   {48, 20, 10, 5},
        {59, 20, 10, 5},   {112, 52, 26, 13}, {128, 20, 10, 5},  {112, 29, 14, 7},
        {112, 27, 14, 7},  {112, 32, 16, 8},  {112, 30, 15, 7},  {112, 29, 14, 7},
        {112, 27, 14, 7},  {112, 32, 16, 8},  {112, 16, 0, 0},   {112, 20, 2, 0},
        {112, 27, 14, 7},  {112, 28, 14, 7},  {112, 27, 14, 7},  {112, 31, 16, 8},
        {112, 28, 14, 7},  {112, 24, 12, 6},  {112, 32, 19, 12},
    }};
    // rgb_only==1: the colour-only branch (alpha kept, except the alpha-only
    // matte modes 17-20 which write alpha regardless of rgb_only).
    static constexpr std::array<std::array<uint8_t, 4>, 39> kTransferGoldensRgbOnly{{
        {64, 42, 21, 11},  {64, 44, 22, 11},  {64, 47, 24, 12},  {64, 42, 21, 11},
        {64, 52, 26, 13},  {64, 12, 6, 3},    {64, 50, 25, 13},  {64, 15, 6, 3},
        {64, 15, 6, 3},    {64, 15, 6, 3},    {64, 20, 10, 5},   {64, 42, 21, 11},
        {64, 32, 16, 8},   {64, 20, 10, 5},   {64, 23, 9, 2},    {64, 23, 9, 2},
        {64, 34, 24, 19},  {48, 20, 10, 5},   {37, 20, 10, 5},   {48, 20, 10, 5},
        {59, 20, 10, 5},   {64, 52, 26, 13},  {64, 20, 10, 5},   {64, 23, 11, 5},
        {64, 10, 5, 2},    {64, 47, 25, 13},  {64, 32, 16, 8},   {64, 23, 11, 5},
        {64, 10, 5, 2},    {64, 52, 26, 13},  {64, 0, 0, 0},     {64, 0, 0, 0},
        {64, 10, 5, 2},    {64, 20, 10, 5},   {64, 10, 5, 2},    {64, 42, 21, 11},
        {64, 20, 10, 5},   {64, 0, 0, 0},     {64, 50, 45, 42},
    }};
    struct GoldenVariant {
      uint32_t mode_flags;
      uint8_t rgb_only;
      const std::array<std::array<uint8_t, 4>, 39>* goldens;
    };
    const std::array<GoldenVariant, 3> variants{{
        {0, 0, &kTransferGoldens},
        {1, 0, &kTransferGoldensPremul},
        {0, 1, &kTransferGoldensRgbOnly},
    }};
    for (const auto& variant : variants) {
      for (int32_t mode = 0; mode <= 38; ++mode) {
        if (!run_transfer_case(mode, variant.mode_flags, variant.rgb_only,
                               (*variant.goldens)[mode])) {
          std::cerr << "composite diagnostic: transfer_rect golden mode_flags="
                    << variant.mode_flags << " rgb_only=" << (int)variant.rgb_only
                    << " mode=" << mode << "\n";
          return false;
        }
      }
    }
  }

  constexpr int32_t rowbytes = 16;
  std::array<unsigned char, rowbytes * 3 + 16> source_guarded{};
  std::array<unsigned char, rowbytes * 3 + 16> destination_guarded{};
  source_guarded.fill(0xA5);
  destination_guarded.fill(0xCC);
  auto* source = source_guarded.data() + 8;
  auto* destination = destination_guarded.data() + 8;
  for (int y = 0; y < 3; ++y) {
    for (int x = 0; x < 3; ++x) {
      const std::array<unsigned char, 4> pixel{
          255, static_cast<unsigned char>(10 + y * 3 + x), 0, 0};
      std::memcpy(source + y * rowbytes + x * 4, pixel.data(), 4);
    }
  }
  std::array<std::byte, kEffectWorldSize> source_world{}, destination_world{};
  make_world(source_world, source, rowbytes, 3, 3);
  make_world(destination_world, destination, rowbytes, 3, 3);
  LegacyRect rect{0, 0, 3, 3};
  if (composite_rect8(&source_world, &rect, 255, &source_world, -1, 0, 1, 0,
                      &destination_world) != 0) {
    std::cerr << "composite diagnostic: clipped upper field call\n";
    return false;
  }
  // Clipping drops source column zero; upper field updates destination rows 0 and 2 only.
  if (destination[1] != 11 || destination[5] != 12 || destination[rowbytes] != 0xCC ||
      destination[2 * rowbytes + 1] != 17 || destination[2 * rowbytes + 5] != 18) {
    std::cerr << "composite diagnostic: clipped upper field values\n";
    return false;
  }
  for (int y = 0; y < 3; ++y) {
    for (int x = 12; x < rowbytes; ++x) {
      if (destination[y * rowbytes + x] != 0xCC) return false;
    }
  }
  std::memset(destination, 0xCC, rowbytes * 3);
  if (composite_rect8(&source_world, &rect, 255, &source_world, 0, 0, 2, 0,
                      &destination_world) != 0 || destination[0] != 0xCC ||
      destination[rowbytes] != 255 || destination[rowbytes + 1] != 13 ||
      destination[2 * rowbytes] != 0xCC) {
    std::cerr << "composite diagnostic: lower field\n";
    return false;
  }
  if (!std::all_of(source_guarded.begin(), source_guarded.begin() + 8,
                   [](unsigned char value) { return value == 0xA5; }) ||
      !std::all_of(source_guarded.end() - 8, source_guarded.end(),
                   [](unsigned char value) { return value == 0xA5; }) ||
      !std::all_of(destination_guarded.begin(), destination_guarded.begin() + 8,
                   [](unsigned char value) { return value == 0xCC; }) ||
      !std::all_of(destination_guarded.end() - 8, destination_guarded.end(),
                   [](unsigned char value) { return value == 0xCC; })) {
    std::cerr << "composite diagnostic: guards\n";
    return false;
  }

  std::array<unsigned char, 12> alias_pixels{255, 1, 0, 0, 255, 2, 0, 0, 255, 3, 0, 0};
  std::array<std::byte, kEffectWorldSize> alias_world{};
  make_world(alias_world, alias_pixels.data(), 12, 3, 1);
  LegacyRect alias_rect{0, 0, 2, 1};
  if (composite_rect8(&alias_world, &alias_rect, 255, &alias_world, 1, 0, 0, 0,
                      &alias_world) != 0 || alias_pixels[5] != 1 || alias_pixels[9] != 2) {
    std::cerr << "composite diagnostic: alias\n";
    return false;
  }
  alias_pixels.fill(0x5a);
  const auto alias_sentinel = alias_pixels;
  LegacyRect outside_rect{5, 0, 9, 1};
  if (composite_rect8(&alias_world, &outside_rect, 255, &alias_world, 0, 0, 0, 0,
                      &alias_world) != 0 || alias_pixels != alias_sentinel) {
    std::cerr << "composite diagnostic: outside no-op\n";
    return false;
  }
  LegacyRect inverted_rect{2, 1, 1, 0};
  if (composite_rect8(&alias_world, &inverted_rect, 255, &alias_world, 0, 0, 0, 0,
                      &alias_world) != 0 || alias_pixels != alias_sentinel) {
    std::cerr << "composite diagnostic: inverted no-op\n";
    return false;
  }
  if (composite_rect8(nullptr, &alias_rect, 255, &alias_world, 0, 0, 0, 0,
                      &alias_world) != kPfErrBadCallbackParam ||
      composite_rect8(&alias_world, nullptr, 255, &alias_world, 0, 0, 0, 0,
                      &alias_world) != kPfErrBadCallbackParam ||
      composite_rect8(&alias_world, &alias_rect, 256, &alias_world, 0, 0, 0, 0,
                      &alias_world) != kPfErrBadCallbackParam ||
      composite_rect8(&alias_world, &alias_rect, 255, &alias_world, 0, 0, 3, 0,
                      &alias_world) != kPfErrBadCallbackParam) {
    std::cerr << "composite diagnostic: invalid arguments\n";
    return false;
  }

  // A padded ARGB16 row can resemble 32F by width; provenance must win over layout.
  std::array<uint16_t, 12> source16{32768, 0, 32768, 1, 32768, 32768, 0, 32767};
  std::array<uint16_t, 12> destination16{};
  std::array<std::byte, kEffectWorldSize> registered16{}, shallow16{}, output16{};
  auto make16 = [](auto& world, void* data) {
    world.fill(std::byte{});
    const int32_t flags = 1, rowbytes = 24, width = 2, height = 1;
    std::memcpy(world.data() + 16, &flags, sizeof(flags));
    std::memcpy(world.data() + 24, &data, sizeof(data));
    std::memcpy(world.data() + 32, &rowbytes, sizeof(rowbytes));
    std::memcpy(world.data() + 36, &width, sizeof(width));
    std::memcpy(world.data() + 40, &height, sizeof(height));
  };
  make16(registered16, source16.data());
  shallow16 = registered16;
  make16(output16, destination16.data());
  if (!dispatch_worlds.register_world(registered16.data(), kPixelFormatArgb64) ||
      !dispatch_worlds.register_world(output16.data(), kPixelFormatArgb64)) {
    std::cerr << "composite diagnostic: register 16\n";
    return false;
  }
  LegacyRect rect16{0, 0, 2, 1};
  if (composite_rect8(registered16.data(), &rect16, 255, shallow16.data(), 0, 0, 0, 0,
      output16.data()) != 0 ||
      !std::equal(source16.begin(), source16.begin() + 8, destination16.begin())) {
    std::cerr << "composite diagnostic: copy 16\n";
    return false;
  }

  std::atomic_bool thread16{false}, thread32{false};
  std::thread deep_thread([&] {
    DispatchWorldFormatScope scope;
    scope.register_world(registered16.data(), kPixelFormatArgb64);
    scope.register_world(output16.data(), kPixelFormatArgb64);
    thread16 = composite_rect8(registered16.data(), &rect16, 255, registered16.data(),
                               0, 0, 0, 0, output16.data()) == 0;
  });
  std::thread float_thread([&] {
    DispatchWorldFormatScope scope;
    scope.register_world(registered16.data(), kPixelFormatArgb128);
    scope.register_world(output16.data(), kPixelFormatArgb128);
    thread32 = composite_rect8(registered16.data(), &rect16, 255, registered16.data(),
                               0, 0, 0, 0, output16.data()) == kPfErrBadCallbackParam;
  });
  deep_thread.join();
  float_thread.join();
  if (!thread16 || !thread32) {
    std::cerr << "composite diagnostic: concurrency " << thread16 << ',' << thread32 << '\n';
    return false;
  }
  std::array<float, 8> source32{{0.5f,2.0f,-0.5f,4.0f, 1.0f,8.0f,0.25f,-2.0f}};
  std::array<float, 8> destination32{};
  LocalEffectWorld source_world32{}, destination_world32{};
  source_world32.data=source32.data(); source_world32.rowbytes=32;
  source_world32.width=2; source_world32.height=1;
  destination_world32.data=destination32.data(); destination_world32.rowbytes=32;
  destination_world32.width=2; destination_world32.height=1;
  const bool source32_registered =
      dispatch_worlds.register_world(&source_world32, kPixelFormatArgb128);
  const bool destination32_registered =
      dispatch_worlds.register_world(&destination_world32, kPixelFormatArgb128);
  const int32_t composite32_result = composite_rect8(
      &source_world32, &rect16, 255, &source_world32, 0, 0, 0, 0, &destination_world32);
  if (!source32_registered || !destination32_registered || composite32_result != 0 ||
      destination32 != source32) {
    std::cerr << "float composite diagnostic: source_registered=" << source32_registered
              << ", destination_registered=" << destination32_registered
              << ", result=" << composite32_result;
    for (float value : destination32) std::cerr << ',' << value;
    std::cerr << '\n';
    return false;
  }
  return true;
}

}  // namespace aexcompat::pf_world_transform
