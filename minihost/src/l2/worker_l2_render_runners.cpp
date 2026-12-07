#include "worker_l2_render_runners.hpp"

#include "generated/aex_abi_contract.hpp"
#include "gpu_memory_world_transport.hpp"
#include "runtime_module_audit.hpp"
#include "worker_active_plugin_context.hpp"
#include "worker_classic_report.hpp"
#include "worker_smart_report.hpp"
#include "worker_ui_event_report.hpp"
#include "worker_world_registry.hpp"

#include <algorithm>
#include <cstring>
#include <iostream>
#include <string>

namespace aexcompat::l2_detail {
namespace {

namespace abi_contract = aexcompat::abi::x86_64_windows;

constexpr std::size_t kInQuality = 192;
constexpr std::size_t kInLocalTimeStep = 236;
constexpr std::size_t kInNumParams = 208;
constexpr std::size_t kInSequenceData = 320;
constexpr std::size_t kOutSequenceData = 56;
constexpr std::size_t kOutMessage = 100;
constexpr int32_t kSequenceSetdown = 8;

template <class T, std::size_t N>
T read_value(const std::array<std::byte, N>& buffer, std::size_t offset) {
  T value{};
  std::memcpy(&value, buffer.data() + offset, sizeof(T));
  return value;
}

template <class T, std::size_t N>
void write_value(std::array<std::byte, N>& buffer, std::size_t offset,
                 T value) {
  std::memcpy(buffer.data() + offset, &value, sizeof(T));
}

template <class CompletionInputs>
void populate_completion_context_fields(
    CompletionInputs& out,
    const RenderBufferIn& input,
    const worker_runtime::invocation::InvocationState& invocation,
    const RenderContextSnapshot& snapshot) {
  out.downsample_x = snapshot.downsample_x;
  out.downsample_y = snapshot.downsample_y;
  out.pixel_aspect_ratio = snapshot.pixel_aspect_ratio;
  out.resolution = {
      snapshot.full_resolution_width > 0 ? snapshot.full_resolution_width
                                         : invocation.external_width,
      snapshot.full_resolution_height > 0 ? snapshot.full_resolution_height
                                          : invocation.external_height};
  out.context_head = {
      read_value<int32_t>(input, kInQuality),
      read_value<int32_t>(input, kInNumParams),
      read_value<int32_t>(input, kInLocalTimeStep),
      read_value<int32_t>(input, abi_contract::IN_FIELD_OFFSET),
      read_value<int32_t>(input, abi_contract::IN_SHUTTER_ANGLE_OFFSET),
      read_value<int32_t>(input, abi_contract::IN_SHUTTER_PHASE_OFFSET)};
  out.context_zoom = {
      read_value<int32_t>(input, abi_contract::IN_WIDTH_OFFSET),
      read_value<int32_t>(input, abi_contract::IN_HEIGHT_OFFSET)};
  out.context_origin = {
      read_value<int32_t>(input,
                          abi_contract::IN_PRE_EFFECT_SOURCE_ORIGIN_X_OFFSET),
      read_value<int32_t>(input,
                          abi_contract::IN_PRE_EFFECT_SOURCE_ORIGIN_Y_OFFSET)};
  // Through the generated contract, like the two sites that write the field
  // (worker_classic_render_runtime.cpp, worker_smart_dispatch.cpp): a
  // regeneration that moved it would otherwise leave the reader describing
  // whatever now lives at 276 while the writers followed the move.
  out.context_extent = {
      read_value<int32_t>(input, abi_contract::IN_OUTPUT_ORIGIN_X_OFFSET),
      read_value<int32_t>(input, abi_contract::IN_OUTPUT_ORIGIN_Y_OFFSET)};
}

}  // namespace

std::optional<int> run_gpu_module_report_preflight(
    int argc, wchar_t** argv,
    const worker_runtime::RuntimeHostHooks& runtime_hooks) {
  // GPU module-audit preflight (#290): authorize the AEXRMA1-listed GPU runtime
  // DLLs, load them via the transport backend, and emit the classified module
  // report the broker re-authenticates before a secure GPU dispatch. argv shape
  // mirrors the params-only manifest convention:
  //   --gpu-module-report-v1 <plugin> <sha256> --runtime-module-authorization-v1 <manifest>
  const bool gpu_module_report_has_dependency_dirs =
      argc == 8 && std::wstring(argv[6]) == L"--dependency-dirs-v1";
  if (!((argc == 6 || gpu_module_report_has_dependency_dirs) &&
        std::wstring(argv[1]) == L"--gpu-module-report-v1" &&
        std::wstring(argv[4]) == L"--runtime-module-authorization-v1")) {
    return std::nullopt;
  }
  namespace wr = worker_runtime;
  namespace tp = gpu_runtime::memory_world_transport;
  // Manifest backend id (1=cuda,2=opencl,3=directx,4=opengl) -> transport
  // framework code (3=cuda,1=opencl,4=directx). OpenGL is inspect-only; a
  // smart-session GPU render never runs on it.
  // Fail-closed identity gate and plugin load are owned by the common runtime
  // admission component. This keeps l2_main from becoming a second plugin-load
  // owner while retaining the GPU-specific audit/report lifecycle below.
  wr::RuntimeAdmissionRequest runtime_request;
  const int request_error = wr::prepare_runtime_request(
      argv[2], argv[3], true, argv[5], runtime_request);
  if (request_error != 0) return request_error;
  if (gpu_module_report_has_dependency_dirs) {
    const int dirs_error =
        wr::apply_dependency_search_dirs(argv[7], runtime_request);
    if (dirs_error != 0) return dirs_error;
  }
  wr::RuntimeContext runtime_context;
  const int admission_error =
      wr::admit_runtime(runtime_hooks, runtime_request, runtime_context);
  if (admission_error != 0) return admission_error;
  const uint32_t backend = wr::authorized_runtime_backend();
  const int32_t framework = backend == 1   ? 3
                            : backend == 2 ? 1
                            : backend == 3 ? 4
                                           : 0;
  if (framework == 0) {
    wr::release_runtime_context(runtime_context);
    return 75;
  }
  const auto release_admitted = [&] {
    wr::release_runtime_context(runtime_context);
  };
  // Load the plug-in and run the DLL-load module audit across the GPU lifecycle,
  // exactly like a sealed render worker: the broker's secure dispatch requires a
  // passing `module_audit` (non-empty worker+plugin sets, >= 3 phases, zero
  // unknowns) on every ok worker, so the preflight must produce one alongside the
  // classified GPU report. The GPU runtime's DriverStore modules classify as
  // `policy` only when the authorization manifest lists them, so the audit passes
  // exactly when the policy enumerates the GPU DLL closure (#300).
  SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 |
                           LOAD_LIBRARY_SEARCH_USER_DIRS);
  wr::ModuleAuditReport& audit = wr::module_audit_report();
  audit.required = true;
  audit.plugin_path = runtime_context.plugin_path;
  audit.post_load = wr::capture_module_audit();  // phase 1: pre-GPU baseline
  if (!tp::begin_backend_context(framework, 0)) {
    release_admitted();
    return 76;
  }
  wr::capture_module_audit_phase();  // phase 2: GPU runtime DLLs loaded
  const std::string report = wr::gpu_module_report_json();
  audit.pre_unload = wr::capture_module_audit();  // phase 3: pre-teardown
  tp::end_backend_context(framework);
  release_admitted();
  // An empty report means the enumeration could not be trusted or no authorized
  // module actually loaded; fail closed rather than emit a report that would
  // authenticate nothing. The broker re-validates the module_audit separately.
  if (report.empty()) return 77;
  std::cout << "{\"module_audit\":" << wr::module_audit_json()
            << ",\"gpu_module_report\":" << report << "}\n";
  return 0;
}

int run_ui_event_route(const UiEventRouteRequest& request,
                       const UiEventRouteHooks& hooks) {
  const auto& invocation = *request.invocation;
  auto& input = *request.input;
  auto& output = *request.output;
  auto& session = *request.session;
  const bool registered_effect_ui =
      (request.custom_ui_registration_events & 4u) != 0;
  const bool registered_layer_ui =
      (request.custom_ui_registration_events & 2u) != 0;
  const bool registered_comp_ui =
      (request.custom_ui_registration_events & 1u) != 0;
  if (invocation.ui_mouse_exited_mode && !registered_layer_ui &&
      !registered_comp_ui) {
    hooks.dispose_arbitrary_defaults(request.entry, input, output);
    if (request.global_error == 0)
      hooks.invoke_global_setdown(request.entry, input.data(), output.data());
    return session.finish(19);
  }
  const char* event_target =
      invocation.custom_ui_interact_mode
          ? "effect_controls"
          : (invocation.drag_event_mode || invocation.ui_mouse_exited_mode ||
                     (!registered_effect_ui && registered_layer_ui)
                 ? "layer"
                 : (!registered_effect_ui && !registered_layer_ui &&
                            registered_comp_ui
                        ? "comp"
                        : "effect_controls"));
  if (invocation.ui_mouse_exited_mode && !registered_layer_ui)
    event_target = "comp";
  *request.ui_context_window_type =
      std::strcmp(event_target, "layer") == 0
          ? 1
          : (std::strcmp(event_target, "comp") == 0 ? 0 : 2);
  worker_runtime::ui_event_execution::Result ui_result;
  const bool ui_dispatched = worker_runtime::ui_event_execution::dispatch(
      {request.entry, &input, &output, request.params_error,
       request.parameter_count_contract_valid,
       &invocation.ui_event_assignments, invocation.ui_event_assignment_mode,
       invocation.adjust_cursor_mode, invocation.draw_event_mode,
       invocation.click_event_mode, invocation.drag_event_mode,
       invocation.ui_lifecycle_mode, invocation.ui_idle_mode,
       invocation.ui_keydown_mode, invocation.ui_mouse_exited_mode,
       invocation.click_x, invocation.click_y, invocation.drag_end_x,
       invocation.drag_end_y, invocation.drag_steps, invocation.keydown_code,
       invocation.keydown_modifiers, *request.ui_context_window_type,
       invocation.custom_ui_interact_mode, invocation.custom_ui_interact_click,
       invocation.custom_ui_interact_drag, invocation.custom_ui_target_slot,
       invocation.custom_ui_surface_width, invocation.custom_ui_surface_height,
       request.ui_context_pointer, request.ui_context,
       request.ui_context_plugin_state, request.ui_transform_point,
       request.ui_transform_point_simple},
      hooks.ui_host_hooks, ui_result);
  const int32_t event_error = ui_dispatched ? ui_result.event_error : -1;
  *request.ui_drag_requested = ui_result.drag_requested;
  *request.ui_drag_calls = ui_result.drag_calls;
  *request.ui_drag_terminated = ui_result.drag_terminated;
  int32_t event_sequence_setdown_error = 0;
  if (void* sequence_data = read_value<void*>(output, kOutSequenceData)) {
    write_value<void*>(input, kInSequenceData, sequence_data);
    uint32_t exception_code = 0;
    event_sequence_setdown_error = hooks.invoke_sequence_selector(
        request.entry, kSequenceSetdown, input.data(), output.data(),
        &exception_code);
    if (exception_code != 0) event_sequence_setdown_error = 512;
    write_value<void*>(input, kInSequenceData, nullptr);
    write_value<void*>(output, kOutSequenceData, nullptr);
  }
  const auto handle_stats = worker_runtime::handles::statistics();
  const bool arbitrary_values_disposed =
      handle_stats.created == handle_stats.disposed + 1;
  const bool defaults_disposed =
      hooks.dispose_arbitrary_defaults(request.entry, input, output);
  const int32_t event_setdown_error =
      request.global_error == 0
          ? hooks.invoke_global_setdown(request.entry, input.data(),
                                        output.data())
          : -1;
  if (!session.prepare_protocol_report()) return session.finish(14);
  hooks.restore_native_stdout();
  const bool ui_event_passed = emit_ui_event_completion_report(
      {invocation.ui_lifecycle_mode, invocation.ui_idle_mode,
       invocation.ui_keydown_mode, invocation.ui_mouse_exited_mode,
       invocation.draw_event_mode, invocation.drag_event_mode,
       invocation.click_event_mode, invocation.custom_ui_interact_mode,
       invocation.custom_ui_interact_click, invocation.custom_ui_interact_drag,
       ui_result.target_slot, ui_result.surface_width, ui_result.surface_height,
       ui_result.follow_up_draw_dispatched, ui_result.follow_up_draw_error,
       ui_result.has_updated_arbitrary_summary, ui_result.updated_arbitrary_summary,
       invocation.drag_steps,
       invocation.keydown_code, invocation.keydown_modifiers, event_target,
       event_error, ui_result.cursor, ui_result.event_out_flags,
       ui_result.changed_value, ui_result.lifecycle_errors,
       ui_result.plugin_state_before_close, ui_result.lifecycle_context_stable,
       ui_result.lifecycle_host_state_cleared,
       ui_result.event_assignments_applied, arbitrary_values_disposed,
       defaults_disposed, hooks.drawbot_objects_empty(),
       event_sequence_setdown_error, event_setdown_error,
       hooks.requested_parameters_json(invocation.ui_event_assignments)});
  return session.finish(ui_event_passed ? 0 : 20);
}

std::optional<int> validate_render_launch(
    const RenderLaunchValidationRequest& request,
    const RenderLaunchValidationHooks& hooks) {
  const auto& invocation = *request.invocation;
  const char* launch_validation_reason = nullptr;
  worker_runtime::parameter_execution::AssignmentValidationFailure
      assignment_failure;
  if (request.rendering_worker && invocation.request_mode) {
    // Preserve the original short-circuit order: record the first rejecting
    // check without evaluating a later contract against an invalid table.
    if (request.params_error != 0)
      launch_validation_reason = "params_setup";
    else if (!request.parameter_count_contract_valid)
      launch_validation_reason = "parameter_count";
    else if (!hooks.validate_requested_assignments(
                 invocation.requested_parameters, &assignment_failure))
      launch_validation_reason = "requested_assignment";
    else if (!hooks.validate_external_aux_parameters())
      launch_validation_reason = "external_aux";
  }
  if (!launch_validation_reason) return std::nullopt;
  // Flush before plug-in teardown, which may itself fault. Only host-owned
  // enum names and integers are emitted; never ids, paths, names or values.
  std::cerr << "stage:session_launch_validation_end error=3 reason="
            << launch_validation_reason;
  if (assignment_failure.reason) {
    std::cerr << " slot=" << assignment_failure.slot
              << " kind="
              << worker_runtime::parameter_execution::requested_kind_name(
                     assignment_failure.kind)
              << " param_type=" << assignment_failure.param_type
              << " assignment_reason=" << assignment_failure.reason;
  }
  std::cerr << '\n' << std::flush;
  const bool reject_smart_route = request.smart_worker &&
      invocation.render_session_mode && request.global_error == 0 &&
      !request.smart_render_supported;
  if (!reject_smart_route) {
    hooks.dispose_arbitrary_defaults(request.entry, *request.input,
                                     *request.output);
    if (request.global_error == 0)
      hooks.invoke_global_setdown(request.entry, request.input->data(),
                                  request.output->data());
    return request.session->finish(3);
  }
  // This path can only send the terminal route-mismatch response. It never
  // dispatches a sequence/frame or accepts pixels using the invalid table.
  // Preserve the launch rejection trace and setup errors in the final report.
  return std::nullopt;
}

int run_classic_render_route(const ClassicRenderRouteRequest& request,
                             const ClassicRenderRouteHooks& hooks) {
  auto& entry = *request.entry;
  auto& input = *request.input;
  auto& output = *request.output;
  const auto& invocation = *request.invocation;
  const auto& bootstrap = *request.bootstrap;
  auto& session = *request.session;

  worker_runtime::active_plugin::Scope active_string_table_scope(
      request.aex_string_table, request.module);
  const auto dispatch = worker_runtime::invocation::run_classic_final_dispatch(
      {entry, &input, &output, &invocation, request.argv,
       bootstrap.params_error, bootstrap.image_render_supported,
       bootstrap.depth_supported, bootstrap.depth_dispatchable,
       bootstrap.advertised_out_flags, bootstrap.advertised_out_flags2,
       bootstrap.smart_render_supported,
       request.cluster_session_active ? request.cluster_swap_hook : nullptr,
       bootstrap.audio_effect_only});
  if (dispatch.case_id_rejected) {
    hooks.common.dispose_arbitrary_defaults(entry, input, output);
    if (bootstrap.global_error == 0)
      hooks.common.invoke_global_setdown(entry, input.data(), output.data());
    return session.finish(2);
  }
  hooks.drain_async_layer_requests();
  // After cluster swaps, `entry` is the CURRENT plug-in's entry (or null when
  // its entrypoint never resolved) and its GLOBAL_SETUP status lives in the
  // swap context; the launch plug-in's global_error no longer describes it.
  const int32_t effective_global_error =
      request.cluster_session_active
          ? request.cluster_swap_context->current_global_error
          : bootstrap.global_error;
  const bool arbitrary_defaults_disposed =
      !entry || hooks.common.dispose_arbitrary_defaults(entry, input, output);
  std::cerr << "stage:global_setdown_begin\n" << std::flush;
  const int32_t setdown_error = effective_global_error == 0 && entry
      ? hooks.common.invoke_global_setdown(entry, input.data(), output.data())
      : -1;
  hooks.common.dispose_all_live_handles();
  request.handle_reclamation_scope->reclaim();
  bool plugin_world_fault =
      world_registry::statistics().invalid_operations != 0;
  std::cerr << "stage:global_setdown_end error=" << setdown_error << "\n"
            << std::flush;
  // A swap failure still gets the completion report below; only its exit code
  // is dedicated (25), so a terminal-audit rejection must not pre-empt it
  // with the generic module-audit code here.
  const auto world_faults_before_providers =
      world_registry::statistics().invalid_operations;
  const bool protocol_report_ready = session.prepare_protocol_report();
  plugin_world_fault = plugin_world_fault ||
      world_registry::statistics().invalid_operations !=
          world_faults_before_providers;
  if (!protocol_report_ready && !dispatch.session_swap_failure)
    return session.finish(14);

  hooks.common.restore_native_stdout();
  ClassicCompletionInputs classic_inputs;
  classic_inputs.render_error = dispatch.render_error;
  classic_inputs.output_coverage = dispatch.output_coverage;
  classic_inputs.global_error = bootstrap.global_error;
  classic_inputs.params_error = bootstrap.params_error;
  classic_inputs.setdown_error = setdown_error;
  classic_inputs.parameter_count_contract_valid =
      bootstrap.parameter_count_contract_valid;
  classic_inputs.guards_intact = dispatch.guards_intact;
  classic_inputs.arbitrary_defaults_disposed = arbitrary_defaults_disposed;
  // A session can serve the requested depth by conversion even when the
  // active plug-in did not advertise it. The advertised fields in a cluster
  // report describe the current member, not the launch member.
  classic_inputs.depth_supported =
      invocation.render_session_mode ? bootstrap.depth_dispatchable
                                     : bootstrap.depth_supported;
  classic_inputs.advertised_depth_supported = request.cluster_session_active
      ? worker_runtime::effect_bootstrap::dispatch_pixel_bytes(
            invocation.external_pixel_bytes,
            request.cluster_swap_context->current_advertised_out_flags,
            request.cluster_swap_context->current_advertised_out_flags2,
            false) == invocation.external_pixel_bytes
      : bootstrap.depth_supported;
  classic_inputs.dispatch_pixel_bytes = dispatch.dispatch_pixel_bytes;
  classic_inputs.session_pixel_bytes =
      invocation.render_session_mode ? invocation.external_pixel_bytes : 0;
  classic_inputs.advertised_out_flags = request.cluster_session_active
      ? request.cluster_swap_context->current_advertised_out_flags
      : bootstrap.advertised_out_flags;
  classic_inputs.advertised_out_flags2 = request.cluster_session_active
      ? request.cluster_swap_context->current_advertised_out_flags2
      : bootstrap.advertised_out_flags2;
  classic_inputs.image_render_supported = bootstrap.image_render_supported;
  classic_inputs.nop_render_advertised = bootstrap.nop_render_advertised;
  classic_inputs.input_write_advertised = bootstrap.input_write_advertised;
  classic_inputs.expand_buffer_advertised = bootstrap.expand_buffer_advertised;
  classic_inputs.shrink_buffer_advertised = bootstrap.shrink_buffer_advertised;
  classic_inputs.case_id = dispatch.case_id;
  classic_inputs.input_hash = dispatch.input_hash;
  classic_inputs.output_hash = dispatch.output_hash;
  classic_inputs.render_width = dispatch.render_width;
  classic_inputs.render_height = dispatch.render_height;
  classic_inputs.render_rowbytes = dispatch.render_rowbytes;
  classic_inputs.thread_errors = dispatch.thread_errors;
  classic_inputs.thread_hashes = dispatch.thread_hashes;
  classic_inputs.thread_guards = dispatch.thread_guards;
  classic_inputs.concurrent_render = dispatch.concurrent_render;
  classic_inputs.persistent_sequence = dispatch.persistent_sequence;
  classic_inputs.persistent_sequence_setup_error =
      dispatch.persistent_sequence_setup_error;
  classic_inputs.persistent_sequence_setdown_error =
      dispatch.persistent_sequence_setdown_error;
  classic_inputs.persistent_frame_errors = dispatch.persistent_frame_errors;
  classic_inputs.persistent_frame_hashes = dispatch.persistent_frame_hashes;
  classic_inputs.flattened_sequence = dispatch.flattened_sequence;
  classic_inputs.sequence_flatten_error = dispatch.sequence_flatten_error;
  classic_inputs.sequence_resetup_error = dispatch.sequence_resetup_error;
  classic_inputs.flattened_handle_replaced = dispatch.flattened_handle_replaced;
  classic_inputs.resetup_handle_replaced = dispatch.resetup_handle_replaced;
  classic_inputs.flattened_handle_host_disposed =
      dispatch.flattened_handle_host_disposed;
  classic_inputs.copied_flattened_sequence = dispatch.copied_flattened_sequence;
  classic_inputs.get_flattened_sequence_data_error =
      dispatch.get_flattened_sequence_data_error;
  classic_inputs.original_sequence_preserved =
      dispatch.original_sequence_preserved;
  classic_inputs.frame_return_message.assign(
      reinterpret_cast<const char*>(output.data() + kOutMessage),
      strnlen_s(reinterpret_cast<const char*>(output.data() + kOutMessage),
                256));
  classic_inputs.request_mode = invocation.request_mode;
  classic_inputs.requested_parameters = &invocation.requested_parameters;
  populate_completion_context_fields(
      classic_inputs, input, invocation,
      hooks.common.read_render_context_snapshot());
  emit_classic_completion_report(classic_inputs);

  // Session fail-closed self-termination paths keep dedicated exit codes so
  // the broker can distinguish protocol violations (23), host-protection
  // invariant failures (24), and cluster swap failures (25, closure-session
  // design §7: quiescence/setdown/unload/audit; a contamination-suspect
  // abort, not a crash) from ordinary render failures (21).
  const int session_exit = dispatch.session_swap_failure ? 25
      : dispatch.session_protocol_violation ? 23
      : dispatch.session_invariant_failure ? 24
      : bootstrap.global_error == 0 && bootstrap.params_error == 0 &&
            bootstrap.parameter_count_contract_valid &&
            ((bootstrap.image_render_supported &&
              (invocation.render_session_mode ? bootstrap.depth_dispatchable
                                              : bootstrap.depth_supported)) ||
             bootstrap.audio_effect_only) &&
            dispatch.render_error == 0 && dispatch.guards_intact &&
            hooks.common.handle_lifetimes_balanced() &&
            hooks.common.world_lifetimes_balanced() && !plugin_world_fault &&
            hooks.common.async_receipt_lifetimes_balanced() &&
            hooks.common.async_layer_requests_balanced() &&
            hooks.common.gpu_memory_lifetimes_balanced() &&
            hooks.common.audio_handle_lifetimes_balanced() &&
            hooks.common.audio_invalid_operations_zero() &&
            hooks.common.param_checkouts_balanced() &&
            hooks.common.render_ui_clean()
        ? 0 : 21;
  if (invocation.render_session_mode && protocol_report_ready)
    session.terminate_after_protocol_report(session_exit);
  if (dispatch.session_swap_failure)
    return session.finish_integrated_report(session_exit);
  if (dispatch.session_protocol_violation || dispatch.session_invariant_failure)
    return session.finish(session_exit);
  // An AUDIO_EFFECT_ONLY session succeeds by passthrough (issue #1048):
  // there is no video selector to support, so its exit is decided by the
  // session mechanics alone, like any other render.
  return session.finish(session_exit);
}

int run_smart_render_route(const SmartRenderRouteRequest& request,
                           const SmartRenderRouteHooks& hooks) {
  auto& input = *request.input;
  auto& output = *request.output;
  const auto& invocation = *request.invocation;
  const auto& bootstrap = *request.bootstrap;
  auto& session = *request.session;

  worker_runtime::active_plugin::Scope active_string_table_scope(
      request.aex_string_table, request.module);
  const auto dispatch = worker_runtime::invocation::run_smart_final_dispatch(
      {request.entry, &input, &output, &invocation, request.argv,
       bootstrap.params_error, bootstrap.image_render_supported,
       bootstrap.depth_supported, bootstrap.depth_dispatchable,
       bootstrap.advertised_out_flags, bootstrap.advertised_out_flags2,
       bootstrap.smart_render_supported, nullptr, false, nullptr,
       bootstrap.global_error});
  if (dispatch.case_id_rejected) {
    hooks.common.dispose_arbitrary_defaults(request.entry, input, output);
    if (bootstrap.global_error == 0)
      hooks.common.invoke_global_setdown(request.entry, input.data(),
                                         output.data());
    return session.finish(2);
  }
  const bool arbitrary_defaults_disposed =
      !request.entry ||
      hooks.common.dispose_arbitrary_defaults(request.entry, input, output);
  std::cerr << "stage:global_setdown_begin\n" << std::flush;
  const int32_t setdown_error = bootstrap.global_error == 0 && request.entry
      ? hooks.common.invoke_global_setdown(request.entry, input.data(),
                                           output.data())
      : -1;
  hooks.common.dispose_all_live_handles();
  request.handle_reclamation_scope->reclaim();
  bool plugin_world_fault =
      world_registry::statistics().invalid_operations != 0;

  bool suite_fault_observed = false;
  bool handle_fault_observed = false;
  bool world_fault_observed = false;
  bool pixel_format_fault_observed = false;
  bool outline_fault_observed = false;
  bool mask_attribute_fault_observed = false;
  bool stream_metadata_fault_observed = false;
  bool keyframe_fault_observed = false;
  bool dynamic_stream_fault_observed = false;
  bool aegp_memory_fault_observed = false;
  // Smart-worker fault-injection probes as a handler table (issue #171):
  // each requested mode runs its verifier in the same order as before.
  const struct SmartFaultProbe {
    bool requested;
    bool (*verify)();
    bool* observed;
  } smart_fault_probes[] = {
      {invocation.suite_release_without_acquire_mode,
       hooks.fault_probes.suite_release_without_acquire,
       &suite_fault_observed},
      {invocation.handle_resize_while_locked_mode,
       hooks.fault_probes.handle_resize_while_locked, &handle_fault_observed},
      {invocation.world_double_dispose_mode,
       hooks.fault_probes.world_double_dispose, &world_fault_observed},
      {invocation.world_allocation_limit_mode,
       hooks.fault_probes.world_allocation_limit, &world_fault_observed},
      {invocation.pixel_format_registry_mode,
       hooks.fault_probes.pixel_format_registry, &pixel_format_fault_observed},
      {invocation.outline_mutation_mode, hooks.fault_probes.outline_mutation,
       &outline_fault_observed},
      {invocation.mask_attribute_mode, hooks.fault_probes.mask_attribute,
       &mask_attribute_fault_observed},
      {invocation.stream_metadata_ownership_mode,
       hooks.fault_probes.stream_metadata_ownership,
       &stream_metadata_fault_observed},
      {invocation.keyframe_ownership_mode,
       hooks.fault_probes.keyframe_ownership, &keyframe_fault_observed},
      {invocation.dynamic_stream_tree_mode,
       hooks.fault_probes.dynamic_stream_tree, &dynamic_stream_fault_observed},
      {invocation.aegp_memory_strings_mode,
       hooks.fault_probes.aegp_memory_strings, &aegp_memory_fault_observed},
  };
  for (const auto& probe : smart_fault_probes)
    if (probe.requested) *probe.observed = probe.verify();

  std::cerr << "stage:global_setdown_end error=" << setdown_error << "\n"
            << std::flush;
  const auto world_faults_before_providers =
      world_registry::statistics().invalid_operations;
  const bool protocol_report_ready = session.prepare_protocol_report();
  plugin_world_fault = plugin_world_fault ||
      world_registry::statistics().invalid_operations !=
          world_faults_before_providers;
  if (!protocol_report_ready) return session.finish(14);

  hooks.common.restore_native_stdout();
  SmartCompletionInputs smart_inputs;
  smart_inputs.smart = &dispatch.smart;
  smart_inputs.lifetime_fault_observed = dispatch.lifetime_fault_observed;
  smart_inputs.suite_fault_observed = suite_fault_observed;
  smart_inputs.handle_fault_observed = handle_fault_observed;
  smart_inputs.world_fault_observed = world_fault_observed;
  smart_inputs.pixel_format_fault_observed = pixel_format_fault_observed;
  smart_inputs.outline_fault_observed = outline_fault_observed;
  smart_inputs.mask_attribute_fault_observed = mask_attribute_fault_observed;
  smart_inputs.stream_metadata_fault_observed = stream_metadata_fault_observed;
  smart_inputs.keyframe_fault_observed = keyframe_fault_observed;
  smart_inputs.dynamic_stream_fault_observed = dynamic_stream_fault_observed;
  smart_inputs.aegp_memory_fault_observed = aegp_memory_fault_observed;
  smart_inputs.global_error = bootstrap.global_error;
  smart_inputs.params_error = bootstrap.params_error;
  smart_inputs.setdown_error = setdown_error;
  smart_inputs.advertised_out_flags = bootstrap.advertised_out_flags;
  smart_inputs.advertised_out_flags2 = bootstrap.advertised_out_flags2;
  smart_inputs.parameter_count_contract_valid =
      bootstrap.parameter_count_contract_valid;
  smart_inputs.arbitrary_defaults_disposed = arbitrary_defaults_disposed;
  // Session conversion serves the requested depth even when the plug-in did
  // not advertise it; keep the raw advertisement separate from that result.
  smart_inputs.depth_supported =
      invocation.render_session_mode ? bootstrap.depth_dispatchable
                                     : bootstrap.depth_supported;
  smart_inputs.advertised_depth_supported = bootstrap.depth_supported;
  smart_inputs.dispatch_pixel_bytes = dispatch.dispatch_pixel_bytes;
  smart_inputs.session_pixel_bytes =
      invocation.render_session_mode ? invocation.external_pixel_bytes : 0;
  smart_inputs.image_render_supported = bootstrap.image_render_supported;
  smart_inputs.smart_render_supported = bootstrap.smart_render_supported;
  smart_inputs.nop_render_advertised = bootstrap.nop_render_advertised;
  smart_inputs.input_write_advertised = bootstrap.input_write_advertised;
  smart_inputs.request_mode = invocation.request_mode;
  smart_inputs.session_mode = invocation.render_session_mode;
  smart_inputs.session_frames_attempted = dispatch.session_frames_attempted;
  smart_inputs.session_sequence_setup_error =
      dispatch.session_sequence_setup_error;
  smart_inputs.session_sequence_setdown_error =
      dispatch.session_sequence_setdown_error;
  smart_inputs.session_render_error = dispatch.session_render_error;
  smart_inputs.session_protocol_violation = dispatch.session_protocol_violation;
  smart_inputs.session_invariant_failure = dispatch.session_invariant_failure;
  smart_inputs.case_id = dispatch.case_id;
  smart_inputs.external_size = {invocation.external_width,
                                invocation.external_height};
  smart_inputs.requested_parameters = &invocation.requested_parameters;
  populate_completion_context_fields(
      smart_inputs, input, invocation,
      hooks.common.read_render_context_snapshot());
  emit_smart_completion_report(smart_inputs);
  std::cout.flush();

  // The smart session shares the render worker's dedicated fail-closed exit
  // codes: protocol violations (23) and host-protection invariant failures
  // (24) stay distinguishable from ordinary smart failures (22).
  const bool smart_host_clean =
      hooks.common.handle_lifetimes_balanced() &&
      hooks.common.world_lifetimes_balanced() && !plugin_world_fault &&
      hooks.common.gpu_memory_lifetimes_balanced() &&
      hooks.common.audio_handle_lifetimes_balanced() &&
      hooks.common.audio_invalid_operations_zero() &&
      hooks.common.param_checkouts_balanced() &&
      hooks.common.render_ui_clean();
  if (invocation.render_session_mode) {
    // Frame-local selector errors were reported through frame_done and the
    // broker owned the continue decision; only session mechanics and host
    // state cleanliness decide the exit.
    const int session_exit = dispatch.session_protocol_violation ? 23
        : dispatch.session_invariant_failure ? 24
        : bootstrap.global_error == 0 && bootstrap.params_error == 0 &&
              bootstrap.parameter_count_contract_valid &&
              bootstrap.image_render_supported &&
              bootstrap.depth_dispatchable &&
              bootstrap.smart_render_supported &&
              dispatch.session_render_error == 0 &&
              dispatch.smart.guards_intact && smart_host_clean
          ? 0 : 22;
    session.terminate_after_protocol_report(session_exit);
  }
  if (dispatch.session_protocol_violation) return session.finish(23);
  if (dispatch.session_invariant_failure) return session.finish(24);
  return session.finish(
      bootstrap.global_error == 0 && bootstrap.params_error == 0 &&
              bootstrap.parameter_count_contract_valid &&
              bootstrap.image_render_supported && bootstrap.depth_supported &&
              dispatch.smart.pre_error == 0 &&
              dispatch.smart.render_error == 0 &&
              dispatch.smart.gpu_setup_error == 0 &&
              dispatch.smart.gpu_setdown_error == 0 &&
              dispatch.smart.rects_valid && dispatch.smart.guards_intact &&
              smart_host_clean
          ? 0 : 22);
}

int run_discovery_selector_route(const DiscoverySelectorRouteRequest& request,
                                 const DiscoverySelectorRouteHooks& hooks) {
  auto& input = *request.input;
  auto& output = *request.output;
  const auto& invocation = *request.invocation;
  const auto& bootstrap = *request.bootstrap;
  auto& session = *request.session;

  std::array<int32_t, 5> lifecycle_errors{-1, -1, -1, -1, -1};
  bool lifecycle_data_null = false;
  bool user_changed_ok = false;
  bool conditional_ui_ok = false;
  if (const auto lifecycle_exit = hooks.run_l2_parameter_lifecycle(
          request.entry, input, output, bootstrap.global_error,
          bootstrap.params_error, lifecycle_errors, lifecycle_data_null,
          user_changed_ok, conditional_ui_ok, invocation.external_width,
          invocation.external_height)) {
    return session.finish(*lifecycle_exit);
  }

  worker_runtime::active_plugin::Scope active_string_table_scope(
      request.aex_string_table, request.module);
  (void)(!request.entry ||
         hooks.dispose_arbitrary_defaults(request.entry, input, output));
  std::cerr << "stage:global_setdown_begin\n" << std::flush;
  const int32_t setdown_error = bootstrap.global_error == 0 && request.entry
      ? hooks.invoke_global_setdown(request.entry, input.data(), output.data())
      : -1;
  hooks.dispose_all_live_handles();
  request.handle_reclamation_scope->reclaim();
  std::cerr << "stage:global_setdown_end error=" << setdown_error << "\n"
            << std::flush;
  if (!session.prepare_protocol_report()) return session.finish(14);
  hooks.emit_report(
      bootstrap.global_error == 0 && bootstrap.params_error == 0
          ? "selectors_completed"
          : "selector_error",
      bootstrap.global_error, bootstrap.params_error, setdown_error, output,
      *request.about_message, lifecycle_errors, lifecycle_data_null);
  return session.finish(
      bootstrap.global_error == 0 && bootstrap.params_error == 0 &&
              bootstrap.parameter_count_contract_valid && user_changed_ok &&
              conditional_ui_ok && bootstrap.about_error == 0 &&
              lifecycle_data_null &&
              std::all_of(lifecycle_errors.begin(), lifecycle_errors.end(),
                          [](auto error) { return error == 0; })
          ? 0 : 20);
}

}  // namespace aexcompat::l2_detail
