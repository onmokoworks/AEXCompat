#pragma once

#include <windows.h>
#include <string>

namespace aexcompat::l2_detail {

// Bounded PiPL / PluginData discovery. The implementation owns the registration
// inventory and selector state; callers consume only the resolved ABI and symbol.
enum class PiplPluginKind { Effect, Aegp, Unknown, Invalid, Missing };

struct PiplEntrypoint {
  PiplPluginKind kind{PiplPluginKind::Unknown};
  std::string symbol;
};

PiplEntrypoint discover_effect_entrypoint(HMODULE module);
const char* unresolved_entrypoint_plugin_kind(PiplPluginKind kind);
std::string unresolved_entrypoint_report_json(PiplPluginKind kind);
std::string plugin_data_inventory_report_json();
bool capture_plugin_data_selector(void*, const wchar_t* value);
void reset_plugin_data_selector();

bool verify_pipl_entrypoint_parser();
bool verify_plugin_data_entrypoint();

}  // namespace aexcompat::l2_detail
