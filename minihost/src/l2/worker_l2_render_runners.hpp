#pragma once

#include <windows.h>

#include "aex_string_table.hpp"
#include "worker_effect_bootstrap.hpp"
#include "worker_handle_runtime.hpp"
#include "worker_invocation_orchestration.hpp"
#include "worker_l2_discovery_session.hpp"
#include "worker_parameter_execution.hpp"
#include "worker_parameter_runtime.hpp"
#include "worker_render_session.hpp"
#include "worker_runtime_admission.hpp"
#include "worker_session.hpp"
#include "worker_ui_event_execution.hpp"

#include <array>
#include <cstddef>
#include <cstdint>
#include <optional>
#include <string>

namespace aexcompat::l2_detail {

using RenderEffectEntry = worker_runtime::effect_bootstrap::EffectEntry;
using RenderBufferIn =
    std::array<std::byte, abi::x86_64_windows::PF_IN_DATA_SIZE>;
using RenderBufferOut =
    std::array<std::byte, abi::x86_64_windows::PF_OUT_DATA_SIZE>;

// GPU module-audit preflight (#290): returns std::nullopt when argv does not
// select `--gpu-module-report-v1`, or the process exit code when it does.
std::optional<int> run_gpu_module_report_preflight(
    int argc, wchar_t** argv,
    const worker_runtime::RuntimeHostHooks& runtime_hooks);

struct UiEventRouteRequest {
  const worker_runtime::invocation::InvocationState* invocation{};
  RenderEffectEntry entry{};
  RenderBufferIn* input{};
  RenderBufferOut* output{};
  int32_t global_error{};
  int32_t params_error{};
  bool parameter_count_contract_valid{};
  worker_runtime::WorkerSession* session{};
  uint32_t custom_ui_registration_events{};
  int32_t* ui_context_window_type{};
  void* ui_context_pointer{};
  void* ui_context{};
  intptr_t* ui_context_plugin_state{};
  void* ui_transform_point{};
  void* ui_transform_point_simple{};
  bool* ui_drag_requested{};
  uint32_t* ui_drag_calls{};
  bool* ui_drag_terminated{};
};

struct UiEventRouteHooks {
  worker_runtime::ui_event_execution::Hooks ui_host_hooks{};
  int32_t (*invoke_sequence_selector)(RenderEffectEntry, int32_t, void*, void*,
                                      uint32_t*){};
  bool (*dispose_arbitrary_defaults)(RenderEffectEntry, RenderBufferIn&,
                                     RenderBufferOut&){};
  int32_t (*invoke_global_setdown)(RenderEffectEntry, void*, void*){};
  void (*restore_native_stdout)(){};
  bool (*drawbot_objects_empty)(){};
  std::string (*requested_parameters_json)(
      const worker_runtime::parameters::RequestedAssignments&){};
};

int run_ui_event_route(const UiEventRouteRequest& request,
                       const UiEventRouteHooks& hooks);

struct RenderLaunchValidationRequest {
  bool rendering_worker{};
  bool smart_worker{};
  const worker_runtime::invocation::InvocationState* invocation{};
  RenderEffectEntry entry{};
  RenderBufferIn* input{};
  RenderBufferOut* output{};
  int32_t global_error{};
  int32_t params_error{};
  bool parameter_count_contract_valid{};
  bool smart_render_supported{};
  worker_runtime::WorkerSession* session{};
};

struct RenderLaunchValidationHooks {
  bool (*validate_requested_assignments)(
      const worker_runtime::parameters::RequestedAssignments&,
      worker_runtime::parameter_execution::AssignmentValidationFailure*){};
  bool (*validate_external_aux_parameters)(){};
  bool (*dispose_arbitrary_defaults)(RenderEffectEntry, RenderBufferIn&,
                                     RenderBufferOut&){};
  int32_t (*invoke_global_setdown)(RenderEffectEntry, void*, void*){};
};

// Returns std::nullopt when launch validation passes (or defers to smart route
// mismatch handling), or the exit code to return immediately from
// worker_main_impl.
std::optional<int> validate_render_launch(
    const RenderLaunchValidationRequest& request,
    const RenderLaunchValidationHooks& hooks);

struct RenderContextSnapshot {
  std::array<int32_t, 2> downsample_x{};
  std::array<int32_t, 2> downsample_y{};
  std::array<int32_t, 2> pixel_aspect_ratio{};
  int32_t full_resolution_width{};
  int32_t full_resolution_height{};
};

struct RenderCommonHooks {
  bool (*dispose_arbitrary_defaults)(RenderEffectEntry, RenderBufferIn&,
                                     RenderBufferOut&){};
  int32_t (*invoke_global_setdown)(RenderEffectEntry, void*, void*){};
  void (*dispose_all_live_handles)(){};
  void (*restore_native_stdout)(){};
  bool (*handle_lifetimes_balanced)(){};
  bool (*world_lifetimes_balanced)(){};
  bool (*async_receipt_lifetimes_balanced)(){};
  bool (*async_layer_requests_balanced)(){};
  bool (*gpu_memory_lifetimes_balanced)(){};
  bool (*audio_handle_lifetimes_balanced)(){};
  bool (*audio_invalid_operations_zero)(){};
  bool (*param_checkouts_balanced)(){};
  bool (*render_ui_clean)(){};
  RenderContextSnapshot (*read_render_context_snapshot)(){};
};

struct ClassicRenderRouteRequest {
  RenderEffectEntry* entry{};
  RenderBufferIn* input{};
  RenderBufferOut* output{};
  const worker_runtime::invocation::InvocationState* invocation{};
  wchar_t** argv{};
  const worker_runtime::effect_bootstrap::Result* bootstrap{};
  worker_runtime::WorkerSession* session{};
  worker_runtime::handles::HandleReclamationScope* handle_reclamation_scope{};
  aex_strings::StringTable* aex_string_table{};
  HMODULE module{};
  const ClusterSwapContext* cluster_swap_context{};
  const worker_render_session::SwapPluginHook* cluster_swap_hook{};
  bool cluster_session_active{};
};

struct ClassicRenderRouteHooks {
  RenderCommonHooks common{};
  void (*drain_async_layer_requests)(){};
};

int run_classic_render_route(const ClassicRenderRouteRequest& request,
                             const ClassicRenderRouteHooks& hooks);

struct SmartFaultProbeHooks {
  bool (*suite_release_without_acquire)(){};
  bool (*handle_resize_while_locked)(){};
  bool (*world_double_dispose)(){};
  bool (*world_allocation_limit)(){};
  bool (*pixel_format_registry)(){};
  bool (*outline_mutation)(){};
  bool (*mask_attribute)(){};
  bool (*stream_metadata_ownership)(){};
  bool (*keyframe_ownership)(){};
  bool (*dynamic_stream_tree)(){};
  bool (*aegp_memory_strings)(){};
};

struct SmartRenderRouteRequest {
  RenderEffectEntry entry{};
  RenderBufferIn* input{};
  RenderBufferOut* output{};
  const worker_runtime::invocation::InvocationState* invocation{};
  wchar_t** argv{};
  const worker_runtime::effect_bootstrap::Result* bootstrap{};
  worker_runtime::WorkerSession* session{};
  worker_runtime::handles::HandleReclamationScope* handle_reclamation_scope{};
  aex_strings::StringTable* aex_string_table{};
  HMODULE module{};
};

struct SmartRenderRouteHooks {
  RenderCommonHooks common{};
  SmartFaultProbeHooks fault_probes{};
};

int run_smart_render_route(const SmartRenderRouteRequest& request,
                           const SmartRenderRouteHooks& hooks);

struct DiscoverySelectorRouteRequest {
  RenderEffectEntry entry{};
  RenderBufferIn* input{};
  RenderBufferOut* output{};
  const worker_runtime::invocation::InvocationState* invocation{};
  const worker_runtime::effect_bootstrap::Result* bootstrap{};
  const std::string* about_message{};
  worker_runtime::WorkerSession* session{};
  worker_runtime::handles::HandleReclamationScope* handle_reclamation_scope{};
  aex_strings::StringTable* aex_string_table{};
  HMODULE module{};
};

struct DiscoverySelectorRouteHooks {
  std::optional<int> (*run_l2_parameter_lifecycle)(
      RenderEffectEntry, RenderBufferIn&, RenderBufferOut&, int32_t, int32_t,
      std::array<int32_t, 5>&, bool&, bool&, bool&, int32_t, int32_t){};
  bool (*dispose_arbitrary_defaults)(RenderEffectEntry, RenderBufferIn&,
                                     RenderBufferOut&){};
  int32_t (*invoke_global_setdown)(RenderEffectEntry, void*, void*){};
  void (*dispose_all_live_handles)(){};
  void (*emit_report)(const char*, int32_t, int32_t, int32_t,
                      const RenderBufferOut&, const std::string&,
                      const std::array<int32_t, 5>&, bool){};
};

int run_discovery_selector_route(const DiscoverySelectorRouteRequest& request,
                                 const DiscoverySelectorRouteHooks& hooks);

}  // namespace aexcompat::l2_detail
