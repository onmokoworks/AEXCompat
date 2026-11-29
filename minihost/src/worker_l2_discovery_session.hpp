#pragma once

#include <windows.h>

#include "aex_string_table.hpp"
#include "worker_cluster_manifest.hpp"
#include "worker_effect_bootstrap.hpp"
#include "worker_invocation_orchestration.hpp"
#include "worker_parameter_runtime.hpp"
#include "worker_render_session.hpp"
#include "worker_runtime_admission.hpp"
#include "worker_session.hpp"

#include <array>
#include <cstddef>
#include <cstdint>
#include <filesystem>
#include <functional>
#include <string>

namespace aexcompat::l2_detail {

using DiscoveryEffectEntry = worker_runtime::effect_bootstrap::EffectEntry;
using DiscoveryBufferIn =
    std::array<std::byte, abi::x86_64_windows::PF_IN_DATA_SIZE>;
using DiscoveryBufferOut =
    std::array<std::byte, abi::x86_64_windows::PF_OUT_DATA_SIZE>;

struct ClusterSwapHooks {
  bool (*load_aex_string_table)(HMODULE, aex_strings::StringTable&){};
  void (*initialize_legacy_support_libraries)(){};
  void (*publish_effect_ref_object)(){};
  bool (*dispose_arbitrary_defaults)(DiscoveryEffectEntry, DiscoveryBufferIn&,
                                     DiscoveryBufferOut&){};
  int32_t (*invoke_global_setdown)(DiscoveryEffectEntry, void*, void*){};
  bool (*sha256)(const std::filesystem::path&, std::string&){};
  void (*set_plugin_file_path)(std::wstring){};
  bool (*parse_parameter_payload)(
      const wchar_t*, worker_runtime::parameters::RequestedAssignments&){};
  bool (*validate_requested_assignments)(
      const worker_runtime::parameters::RequestedAssignments&){};
};

// Render-session cluster swap (closure-session design §4.1): the session
// frame loop owns SEQUENCE teardown and the swap_done response; this hook
// owns everything from GLOBAL_SETDOWN to GLOBAL_SETUP/PARAMS_SETUP and the
// payload swap. A hard failure means the worker exits with the dedicated
// swap-failure exit code without answering.
struct ClusterSwapContext {
  worker_runtime::WorkerSession* session{};
  DiscoveryEffectEntry* entry{};
  worker_runtime::effect_bootstrap::State* effect_state{};
  worker_runtime::invocation::InvocationState* invocation{};
  const worker_runtime::cluster::Manifest* manifest{};
  std::function<worker_runtime::effect_bootstrap::Result(DiscoveryEffectEntry)>
      run_bootstrap;
  ClusterSwapHooks hooks{};
  int32_t current_plugin_index{0};
  int32_t current_global_error{-1};
  uint32_t current_advertised_out_flags{};
  uint32_t current_advertised_out_flags2{};
  // String table of the currently loaded plug-in (#396): swapped in place so
  // the thread-local active pointer tracks the session's current plug-in.
  aex_strings::StringTable aex_string_table;
};

worker_render_session::SwapPluginResult cluster_swap_invoke(
    void* opaque, int32_t plugin_index);

// Wires the in-place cluster session (#751/#816) if the launch is a classic
// render session carrying a cluster manifest. Returns 0 on success (or when
// no cluster manifest was supplied), or a non-zero exit code for the caller
// to pass to session.finish(...).
int setup_cluster_swap_session(
    bool render_worker,
    worker_runtime::invocation::InvocationState& invocation,
    const wchar_t* launch_sha256_arg,
    worker_runtime::WorkerSession& session,
    DiscoveryEffectEntry& entry,
    worker_runtime::effect_bootstrap::State& effect_state,
    const std::function<worker_runtime::effect_bootstrap::Result(
        DiscoveryEffectEntry)>& run_bootstrap,
    int32_t global_error,
    uint32_t advertised_out_flags,
    uint32_t advertised_out_flags2,
    const ClusterSwapHooks& hooks,
    worker_runtime::cluster::Manifest& cluster_manifest,
    ClusterSwapContext& cluster_swap_context,
    worker_render_session::SwapPluginHook& cluster_swap_hook);

struct DiscoverySessionHooks {
  bool (*load_aex_string_table)(HMODULE, aex_strings::StringTable&){};
  void (*initialize_legacy_support_libraries)(){};
  void (*publish_effect_ref_object)(){};
  worker_runtime::effect_bootstrap::Result (*run_inspect)(
      worker_runtime::effect_bootstrap::State&, DiscoveryEffectEntry){};
  bool (*dispose_arbitrary_defaults)(DiscoveryEffectEntry, DiscoveryBufferIn&,
                                     DiscoveryBufferOut&){};
  int32_t (*invoke_global_setdown)(DiscoveryEffectEntry, void*, void*){};
  bool (*teardown_cor_birth_sequence)() noexcept{};
  bool (*teardown_bib_suite)(void*) noexcept{};
  uint32_t (*bib_termination_attempt_count)() noexcept{};
  std::string (*build_l2_report_json)(
      const char*, int32_t, int32_t, int32_t, const DiscoveryBufferOut&,
      const std::string&, const std::array<int32_t, 5>&, bool, bool){};
  void (*set_plugin_file_path)(std::wstring){};
};

// Discovery session (closure-session design §4.2, issue #405): the worker
// starts with no plug-in loaded, pins the shared closure once, and answers
// inspect_plugin messages with the same params-only inspect the one-shot
// `--l2-params-only` path runs (ABOUT omitted, GLOBAL_SETUP -> PARAMS_SETUP).
int run_discovery_session(
    const std::wstring& manifest_argument,
    const worker_runtime::RuntimeHostHooks& runtime_hooks,
    const DiscoverySessionHooks& hooks);

}  // namespace aexcompat::l2_detail
