#include "worker_memory_fill.hpp"
#include "worker_render_report.hpp"
#include "worker_callback_diagnostics.hpp"
#include "worker_json_writer.hpp"
#include "runtime_module_audit.hpp"

#include "gpu_directx_backend.hpp"
#include "gpu_memory_world_transport.hpp"
#include "gpu_opencl_backend.hpp"
#include "worker_aegp_async_layer_runtime.hpp"
#include "worker_bee_scene_facade.hpp"
#include "worker_handle_runtime.hpp"
#include "worker_parameter_runtime.hpp"
#include "worker_pf_path_runtime.hpp"
#include "worker_render_receipts.hpp"
#include "worker_selector_dispatch.hpp"
#include "worker_suite_call_slot_probe.hpp"
#include "worker_suite_registry.hpp"
#include "worker_world_registry.hpp"

#include <cstddef>
#include <ostream>
#include <string>
#include <vector>

namespace aexcompat::worker_render_report {

namespace {
using aexcompat::worker_json::JsonWriter;

template <typename T, std::size_t N>
void field_int_array(JsonWriter& w, std::string_view key,
                     const std::array<T, N>& values) {
  w.key(key).begin_array();
  for (const T& v : values) w.int_value(static_cast<int64_t>(v));
  w.end_array();
}

template <typename T, std::size_t N>
void field_double_array(JsonWriter& w, std::string_view key,
                        const std::array<T, N>& values) {
  w.key(key).begin_array();
  for (const T& v : values) w.double_value(static_cast<double>(v));
  w.end_array();
}

std::string plugin_world_reclamation_json() {
  const auto s = aexcompat::world_registry::statistics();
  std::ostringstream out;
  JsonWriter w(out, /*needs_comma=*/true);
  w.field_uint("plugin_leaked_worlds_reclaimed", s.reclaimed)
      .field_uint("plugin_leaked_world_bytes_reclaimed", s.reclaimed_bytes)
      .field_bool("plugin_world_leak_warning", s.reclaimed != 0);
  return out.str();
}
}  // namespace

ReportSnapshot::ReportSnapshot(const std::ios& formatting_source) {
  stream_.copyfmt(formatting_source);
}

// Legacy callers do not install conformance render settings and already
// preflight their input worlds as premultiplied. Keep that contract unless an
// explicit --conformance-render-settings-v1 trailer overrides it.
std::string g_conformance_premultiplication = "premultiplied";
std::string g_conformance_renderer = "software";
bool g_conformance_render_settings_seen = false;

bool narrow_ascii_checked(const std::wstring& text, std::string& output) {
  output.clear();
  output.reserve(text.size());
  for (wchar_t character : text) {
    if (character < L' ' || character > L'~') return false;
    output.push_back(static_cast<char>(character));
  }
  return true;
}

bool parse_conformance_render_settings(const wchar_t* encoded) {
  if (!encoded) return false;
  std::vector<std::wstring> fields;
  std::wstring value(encoded);
  std::size_t start = 0;
  while (start <= value.size()) {
    const std::size_t end = value.find(L'|', start);
    fields.push_back(value.substr(start, end == std::wstring::npos ? end : end - start));
    if (end == std::wstring::npos) break;
    start = end + 1;
  }
  if (fields.size() != 6 || fields[0] != L"v1" || fields[2] != L"0" ||
      fields[3] != L"-" || fields[4] != L"0" ||
      (fields[1] != L"straight" && fields[1] != L"premultiplied" &&
       fields[1] != L"opaque") ||
      (fields[5] != L"AEXCompat CPU" && fields[5] != L"software")) return false;
  std::string premultiplication;
  std::string renderer;
  if (!narrow_ascii_checked(fields[1], premultiplication) ||
      !narrow_ascii_checked(fields[5], renderer)) return false;
  g_conformance_premultiplication = std::move(premultiplication);
  g_conformance_renderer = std::move(renderer);
  g_conformance_render_settings_seen = true;
  return true;
}

std::string conformance_render_settings_report_json() {
  std::ostringstream out;
  JsonWriter w(out, /*needs_comma=*/true);
  if (!g_conformance_render_settings_seen) {
    w.field_null("render_settings");
    return out.str();
  }
  w.key("render_settings")
      .begin_object()
      .field("premultiplication", g_conformance_premultiplication)
      .key("color_management")
      .begin_object()
      .field_bool("enabled", false)
      .field_null("working_space")
      .end_object()
      .field_bool("linear_light", false)
      .field("renderer", g_conformance_renderer)
      .end_object();
  return out.str();
}

void append_custom_ui(ReportSnapshot& report, const CustomUiSnapshot& value) {
  JsonWriter w(report.stream(), /*needs_comma=*/true);
  w.field_bool("custom_ui_click_dispatched", value.click_dispatched)
      .field_int("custom_ui_click_error", value.click_error)
      .field_int("custom_ui_click_out_flags", value.click_out_flags)
      .field_bool("custom_ui_click_changed_value", value.click_changed_value)
      .field_bool("custom_ui_draw_dispatched", value.draw_dispatched)
      .field_int("custom_ui_draw_error", value.draw_error)
      .field_int("custom_ui_draw_out_flags", value.draw_out_flags);
  field_int_array(w, "custom_ui_lifecycle_errors", value.lifecycle_errors);
  w.field_bool("custom_ui_context_closed", value.context_closed)
      .field_uint("app_color_picker_calls", value.color_picker_calls)
      .field_uint("app_invalidate_rect_calls", value.invalidate_rect_calls);
  field_double_array(w, "picker_color_rgba", value.picker_color);
}

void finish_requested_parameters(
    ReportSnapshot& report, const RequestedParametersSnapshot& value) {
  JsonWriter w(report.stream(), /*needs_comma=*/true);
  w.field_raw("requested_parameters", value.parameters_json)
      .field_int("requested_amount", value.amount)
      .field_int("requested_direction", value.direction)
      .field_int("requested_seed", value.seed)
      .field_double("requested_mix", value.mix, 17)
      .field_int("requested_invert_map", value.invert_map)
      .field_bool("render_performed", value.render_performed)
      .field("worker_admitted_plugin_sha256",
             aexcompat::worker_runtime::module_audit_report()
                 .worker_admitted_plugin_sha256)
      .field_raw("module_audit", value.module_audit_json)
      .raw_fragment(conformance_render_settings_report_json())
      .end_object();
  report.stream() << '\n';
}

void emit_classic_complete(ReportSnapshot& output, const ClassicEmission& value) {
  begin_classic(output, value.report.head);
  append_audio(output, value.report.audio);
  JsonWriter w(output.stream(), /*needs_comma=*/true);
  w.field_bool("render_selector_dispatched", value.selector_dispatched)
      .field_bool("depth_supported", value.depth_supported)
      .field_bool("advertised_depth_supported", value.advertised_depth_supported)
      .field_int("dispatch_pixel_bytes", value.dispatch_pixel_bytes)
      .field_int("render_error", value.render_error);
  append_classic_sequence(output, value.report.sequence);
  append_classic_frame(output, value.report.frame);
  append_custom_ui(output, value.custom_ui);
  append_classic_subsystems(output, value.subsystems);
  append_gpu_diagnostics(output, value.gpu);
  append_seh_diagnostics(output, value.seh);
  append_classic_callbacks(output, value.report.callbacks);
  append_classic_threads(output, value.report.threads);
  append_classic_context(output, value.report.context);
  finish_requested_parameters(output, value.requested);
}

void begin_classic(ReportSnapshot& report, const ClassicReport::Head& value) {
  JsonWriter w(report.stream(), /*needs_comma=*/false);
  w.begin_object()
      .field_int("schema_version", 1)
      .field("stage", "classic_render")
      .field("status", value.completed ? "render_completed" : "render_failed")
      .field_int("global_setup_error", value.global_setup_error)
      .field_int("params_setup_error", value.params_setup_error)
      .field_uint("advertised_out_flags", value.advertised_out_flags)
      .field_uint("advertised_out_flags2", value.advertised_out_flags2)
      .field_bool("image_render_supported", value.image_render_supported)
      .field_bool("nop_render_advertised", value.nop_render_advertised)
      .field_bool("input_write_advertised", value.input_write_advertised)
      .field_bool("expand_buffer_advertised", value.expand_buffer_advertised)
      .field_bool("shrink_buffer_advertised", value.shrink_buffer_advertised)
      .field_bool("input_buffer_writable", value.input_write_advertised)
      .field_bool("wide_time_checkout_allowed", value.wide_time_checkout_allowed)
      .field_uint("rejected_temporal_param_checkouts",
                  value.rejected_temporal_param_checkouts)
      .field_bool("shutter_dependency_advertised",
                  value.shutter_dependency_advertised);
}

void append_classic_sequence(ReportSnapshot& report, const ClassicReport::Sequence& value) {
  JsonWriter w(report.stream(), /*needs_comma=*/true);
  w.field_bool("persistent_sequence", value.persistent)
      .field_int("persistent_sequence_setup_error", value.setup_error)
      .field_int("persistent_sequence_setdown_error", value.setdown_error);
  field_int_array(w, "persistent_frame_errors", value.frame_errors);
  w.key("persistent_frame_hashes")
      .begin_array()
      .string_value(value.frame_hashes[0])
      .string_value(value.frame_hashes[1])
      .end_array()
      .field_bool("flattened_sequence", value.flattened)
      .field_int("sequence_flatten_error", value.flatten_error)
      .field_int("sequence_resetup_error", value.resetup_error)
      .field_bool("flattened_handle_replaced", value.flattened_handle_replaced)
      .field_bool("resetup_handle_replaced", value.resetup_handle_replaced)
      .field_bool("flattened_handle_host_disposed",
                  value.flattened_handle_host_disposed)
      .field_bool("copied_flattened_sequence", value.copied_flattened)
      .field_int("get_flattened_sequence_data_error", value.get_flattened_error)
      .field_bool("original_sequence_preserved", value.original_preserved);
}

void append_audio(ReportSnapshot& report, const ClassicReport::Audio& value) {
  JsonWriter w(report.stream(), /*needs_comma=*/true);
  w.field_bool("audio_usage_advertised", value.usage_advertised)
      .field_bool("audio_checkout_allowed", value.checkout_allowed)
      .field_bool("audio_source_available", value.source_available)
      .field_uint("unadvertised_audio_checkout_calls",
                  value.unadvertised_checkout_calls)
      .field_uint("rejected_unadvertised_audio_checkouts",
                  value.rejected_unadvertised_checkouts)
      .field_uint("rejected_audio_format_requests", value.rejected_format_requests)
      .field_uint("audio_handle_exhaustions", value.handle_exhaustions)
      .field_uint("peak_live_audio_handles", value.peak_live_handles)
      .field_int("last_audio_checkout_index", value.last_checkout_index)
      .field_uint("audio_checkout_calls", value.checkout_calls)
      .field_uint("audio_checkin_calls", value.checkin_calls)
      .field_uint("automatic_audio_checkins", value.automatic_checkins)
      .field_uint("audio_get_data_calls", value.get_data_calls)
      .field_uint("invalid_audio_operations", value.invalid_operations)
      .field_int("last_audio_checkout_start_time", value.last_checkout_start_time)
      .field_int("last_audio_checkout_duration", value.last_checkout_duration)
      .field_uint("last_audio_checkout_time_scale", value.last_checkout_time_scale)
      .field_int("last_audio_window_start_sample", value.last_window_start_sample)
      .field_int("last_audio_window_sample_count", value.last_window_sample_count)
      .field_int("last_audio_window_silence_samples",
                 value.last_window_silence_samples)
      .field_uint("last_audio_output_rate_fixed", value.last_output_rate)
      .field_int("last_audio_output_bytes_per_sample",
                 value.last_output_bytes_per_sample)
      .field_int("last_audio_output_channels", value.last_output_channels)
      .field_int("last_audio_output_format", value.last_output_format)
      .field_int("last_audio_returned_sample_frames",
                 value.last_returned_sample_frames)
      .field_bool("audio_lifetimes_balanced", value.lifetimes_balanced);
}

void append_classic_frame(ReportSnapshot& report, const ClassicReport::Frame& value) {
  JsonWriter w(report.stream(), /*needs_comma=*/true);
  w.field_int("global_setdown_error", value.global_setdown_error)
      .field_preescaped("return_message", value.escaped_return_message)
      .field("case_id", value.case_id)
      .field("pixel_format", value.pixel_format)
      .field_int("width", value.width)
      .field_int("height", value.height)
      .field_int("rowbytes", value.rowbytes)
      .field_int("bytes_written_per_row", value.bytes_written_per_row)
      .field_int("undefined_tail_bytes_per_row",
                 value.undefined_tail_bytes_per_row)
      .field("input_sha256", value.input_sha256)
      .field("output_sha256", value.output_sha256)
      .field_bool("guard_bytes_intact", value.guard_bytes_intact)
      .raw_fragment(aexcompat::callback_diagnostics::report_field_json())
      .raw_fragment(value.world_debug_json);
  append_output_coverage(report, value.output_coverage);
}

void append_output_coverage(
    ReportSnapshot& report,
    const aexcompat::worker_runtime::output_coverage::Result& coverage) {
  JsonWriter w(report.stream(), /*needs_comma=*/true);
  w.raw_fragment(aexcompat::memory_fill::report());
  w.key("output_coverage")
      .begin_object()
      .field_bool("inspected", coverage.geometry_valid)
      .field_uint("promised_pixels", coverage.promised_pixels)
      .field_uint("unwritten_pixels", coverage.unwritten_pixels)
      .field_double("unwritten_percent",
                    coverage.promised_pixels == 0
                        ? 0.0
                        : 100.0 * static_cast<double>(coverage.unwritten_pixels) /
                              static_cast<double>(coverage.promised_pixels));
  field_int_array(w, "bbox", coverage.bbox);
  w.field_uint("max_row_run", coverage.max_row_run)
      .field_uint("max_column_run", coverage.max_column_run)
      .field_bool("validation_failed", coverage.host_validation_failed);
  if (coverage.host_validation_failed && coverage.geometry_valid &&
      coverage.unwritten_pixels != 0) {
    w.field("failure_reason", "partial_unwritten_output");
  } else {
    w.field_null("failure_reason");
  }
  w.end_object();
}

void append_classic_threads(ReportSnapshot& report, const ClassicReport::Threads& value) {
  JsonWriter w(report.stream(), /*needs_comma=*/true);
  w.field_bool("concurrent_render", value.concurrent)
      .field_int("thread_1_error", value.errors[0])
      .field_int("thread_2_error", value.errors[1])
      .field("thread_1_sha256", value.hashes[0])
      .field("thread_2_sha256", value.hashes[1])
      .field_bool("thread_1_guards_intact", value.guards_intact[0])
      .field_bool("thread_2_guards_intact", value.guards_intact[1]);
}

void append_classic_callbacks(ReportSnapshot& report, const ClassicReport::Callbacks& value) {
  JsonWriter w(report.stream(), /*needs_comma=*/true);
  w.field_bool("param_checkouts_balanced", value.param_checkouts_balanced)
      .field_int("param_checkout_calls", value.param[0])
      .field_int("param_checkin_calls", value.param[1])
      .field_int("automatic_param_checkins", value.param[2])
      .field_int("invalid_param_checkins", value.param[3])
      .field_int("redundant_param_checkins", value.param[8])
      .field_int("last_param_checkout_index", value.param[4])
      .field_int("last_param_checkout_time", value.param[5])
      .field_int("last_param_checkout_time_step", value.param[6])
      .field_int("last_param_checkout_time_scale", value.param[7])
      .field_preescaped("options_button_name", value.escaped_options_button_name)
      .field_int("options_button_name_calls", value.host[0])
      .field_int("channel_count_queries", value.host[1])
      .field_int("transform_world_calls", value.host[2])
      .field_int("last_transform_x", value.host[3])
      .field_int("last_transform_y", value.host[4])
      .field_int("last_transform_opacity", value.host[5])
      .field_int("abort_calls", value.host[6])
      .field_int("progress_calls", value.host[7])
      .field_int("register_ui_calls", value.host[8])
      .field_int("last_progress_current", value.host[9])
      .field_int("last_progress_total", value.host[10]);
}

void append_classic_context(ReportSnapshot& report, const ClassicReport::Context& value) {
  JsonWriter w(report.stream(), /*needs_comma=*/true);
  w.field_bool("request_mode", value.request_mode);
  field_int_array(w, "downsample_x", value.downsample_x);
  field_int_array(w, "downsample_y", value.downsample_y);
  field_int_array(w, "pixel_aspect_ratio", value.pixel_aspect_ratio);
  field_int_array(w, "full_resolution_dimensions",
                  value.full_resolution_dimensions);
  w.field_int("quality", value.scalar_metadata[0])
      .field_int("in_data_num_params", value.scalar_metadata[1])
      .field_int("local_time_step", value.scalar_metadata[2])
      .field_int("field", value.scalar_metadata[3])
      .field_int("shutter_angle_fixed", value.scalar_metadata[4])
      .field_int("shutter_phase_fixed", value.scalar_metadata[5]);
  field_int_array(w, "in_data_dimensions", value.input_dimensions);
  field_int_array(w, "pre_effect_source_origin", value.pre_effect_source_origin);
  field_int_array(w, "output_origin", value.output_origin);
}

void begin_smart(ReportSnapshot& report, const SmartReport::Head& v) {
  const bool route_mismatch = v.setup_flags[0] == 0 && !v.advertised[1];
  JsonWriter w(report.stream(), /*needs_comma=*/false);
  w.begin_object()
      .field_int("schema_version", 1)
      .field("stage", "smartfx_render")
      .field("status",
             v.completed && !route_mismatch ? "render_completed" : "render_failed")
      .field_int("global_setup_error", v.setup_flags[0])
      .field_int("params_setup_error", v.setup_flags[1])
      .field_int("advertised_out_flags", v.setup_flags[2])
      .field_int("advertised_out_flags2", v.setup_flags[3])
      .field_bool("image_render_supported", v.advertised[0])
      .field_bool("smart_render_supported", v.advertised[1])
      .field_bool("nop_render_advertised", v.advertised[2])
      .field_bool("input_write_advertised", v.advertised[3])
      .field_bool("input_buffer_writable", v.advertised[3])
      .field_bool("wide_time_checkout_allowed", v.runtime_flags[0]);
  if (route_mismatch) {
    w.key("route_mismatch")
        .begin_object()
        .field("reason", "smart_render_not_advertised")
        .field_int("advertised_out_flags2", v.setup_flags[3])
        .end_object();
  }
  append_temporal_checkout_counters(report.stream(), v.temporal_checkout_counters);
  w.field_bool("shutter_dependency_advertised", v.runtime_flags[1])
      .field_bool("smart_pre_render_dispatched", v.runtime_flags[2] && !route_mismatch)
      .field_bool("smart_render_selector_dispatched", v.runtime_flags[3])
      .field_int("comp_bg_color_success_count", v.host_context[0])
      .field_int("comp_bg_color_rejection_count", v.host_context[1])
      .field_int("guid_mix_in_call_count", v.host_context[2])
      .field_int("guid_mix_in_success_count", v.host_context[3])
      .field_int("guid_mix_in_rejection_count", v.host_context[4])
      .field_int("guid_mix_in_last_size", v.host_context[5])
      .field_int("guid_mix_in_max_size", v.host_context[6])
      .field_int("guid_mix_in_size_limit", v.host_context[7])
      .field_int("guid_mix_in_last_result", v.host_context[8])
      .field_bool("depth_supported", v.depth_supported)
      .field_bool("advertised_depth_supported", v.advertised_depth_supported)
      .field_int("dispatch_pixel_bytes", v.dispatch_pixel_bytes)
      .field_int("pre_render_error", v.selector_errors[0])
      .field_int("smart_render_error", v.selector_errors[1])
      .field_int("smart_render_selector_error", v.selector_errors[2])
      .field_int("gpu_device_setup_error", v.selector_errors[3])
      .field_int("gpu_device_setdown_error", v.selector_errors[4])
      .field_int("gpu_device_setdown_exception_code", v.selector_errors[5])
      .field_bool("gpu_render_possible", v.gpu_flags[0])
      .field_bool("gpu_render_dispatched", v.gpu_flags[1])
      .field_int("checkout_time", v.checkout_time[0])
      .field_int("checkout_time_step", v.checkout_time[1])
      .field_int("checkout_time_scale", v.checkout_time[2])
      .field_bool("roi_contract_valid", v.roi_contract_valid);
  field_int_array(w, "input_checkout_request", v.input_checkout);
  field_int_array(w, "map_checkout_request", v.map_checkout);
  field_int_array(w, "input_checkout_result_rect", v.input_checkout_result);
  field_int_array(w, "map_checkout_result_rect", v.map_checkout_result);
  w.field_uint("malformed_checkout_request_count", v.malformed_checkout_requests)
      .field_uint("empty_checkout_pixel_denial_count", v.empty_checkout_pixel_denials)
      .field_uint("empty_layer_param_checkout_count", v.empty_layer_param_checkouts)
      .field_uint("empty_layer_param_pixel_checkout_count",
                  v.empty_layer_param_pixel_checkouts)
      .field_bool("returns_extra_pixels", v.returns_extra_pixels)
      .field_bool("result_within_request", v.result_within_request)
      .field_bool("extra_pixels_contract_violation", v.extra_pixels_contract_violation)
      .field_bool("empty_result_rect", v.empty_result_rect)
      .field_bool("empty_result_passthrough", v.empty_result_passthrough)
      .field_int("global_setdown_error", v.global_setdown_error)
      .field("case_id", v.case_id)
      .field("pixel_format", v.pixel_format)
      .field_int("width", v.dimensions[0])
      .field_int("height", v.dimensions[1])
      .field_int("rowbytes", v.dimensions[2])
      .field("premultiplication", g_conformance_premultiplication)
      .key("input_world")
      .begin_object()
      .field_int("width", v.input_world_dimensions[0])
      .field_int("height", v.input_world_dimensions[1])
      .field_int("row_bytes", v.input_world_dimensions[0] * v.pixel_bytes)
      .field("pixel_format", v.pixel_format)
      .field("premultiplication", g_conformance_premultiplication)
      .key("extent_hint")
      .begin_object()
      .field_int("left", 0)
      .field_int("top", 0)
      .field_int("right", v.input_world_dimensions[0])
      .field_int("bottom", v.input_world_dimensions[1])
      .end_object()
      .end_object()
      .key("output_world")
      .begin_object()
      .field_int("width", v.dimensions[0])
      .field_int("height", v.dimensions[1])
      .field_int("row_bytes", v.dimensions[2])
      .field("pixel_format", v.pixel_format)
      .field("premultiplication", g_conformance_premultiplication)
      .key("extent_hint")
      .begin_object()
      .field_int("left", v.output_extent_hint[0])
      .field_int("top", v.output_extent_hint[1])
      .field_int("right", v.output_extent_hint[2])
      .field_int("bottom", v.output_extent_hint[3])
      .end_object()
      .end_object()
      .field_int("bytes_written_per_row", v.dimensions[2])
      .field_int("undefined_tail_bytes_per_row", 0)
      .field("input_sha256", v.input_sha256)
      .field("output_sha256", v.output_sha256)
      .field_bool("result_rects_valid", v.result_rects_valid)
      .raw_fragment(aexcompat::callback_diagnostics::report_field_json())
      .raw_fragment(v.world_debug_json);
}

void append_smart_context(ReportSnapshot& report, const SmartReport::Context& v) {
  JsonWriter w(report.stream(), /*needs_comma=*/true);
  field_int_array(w, "result_rect", v.result_rect);
  field_int_array(w, "max_result_rect", v.max_result_rect);
  w.field_bool("guard_bytes_intact", v.validity[0])
      .field_bool("output_pixels_valid", v.validity[1])
      .field_bool("output_samples_finite", v.output_samples_finite)
      .field_bool("param_checkouts_balanced", v.validity[2])
      .field_int("param_checkout_calls", v.parameter_checkouts[0])
      .field_int("param_checkin_calls", v.parameter_checkouts[1])
      .field_int("automatic_param_checkins", v.parameter_checkouts[2])
      .field_int("invalid_param_checkins", v.parameter_checkouts[3])
      .field_int("redundant_param_checkins", v.parameter_checkouts[4])
      .field_bool("request_mode", v.request_mode);
  field_int_array(w, "downsample_x", v.downsample_x);
  field_int_array(w, "downsample_y", v.downsample_y);
  field_int_array(w, "pixel_aspect_ratio", v.pixel_aspect_ratio);
  field_int_array(w, "full_resolution_dimensions", v.full_resolution_dimensions);
  w.field_int("quality", v.scalar_metadata[0])
      .field_int("in_data_num_params", v.scalar_metadata[1])
      .field_int("local_time_step", v.scalar_metadata[2])
      .field_int("field", v.scalar_metadata[3])
      .field_int("shutter_angle_fixed", v.scalar_metadata[4])
      .field_int("shutter_phase_fixed", v.scalar_metadata[5]);
  field_int_array(w, "in_data_dimensions", v.input_dimensions);
  field_int_array(w, "pre_effect_source_origin", v.pre_effect_source_origin);
  field_int_array(w, "output_origin", v.output_origin);
}

void append_smart_lifetimes(ReportSnapshot& report, const SmartReport::Lifetimes& v) {
  JsonWriter w(report.stream(), /*needs_comma=*/true);
  w.field("mask_scene_id", v.mask_scene_id)
      .field_int("mask_count", v.mask_geometry[0])
      .field_int("mask_open_count", v.mask_geometry[1])
      .field_int("mask_tangent_vertex_count", v.mask_geometry[2])
      .field_bool("mask_lifetimes_balanced", v.mask_balanced)
      .field_int("mask_handles_acquired", v.mask_handles[0])
      .field_int("mask_handles_disposed", v.mask_handles[1])
      .field_int("stream_handles_acquired", v.mask_handles[2])
      .field_int("stream_handles_disposed", v.mask_handles[3])
      .field_int("stream_values_acquired", v.mask_handles[4])
      .field_int("stream_values_disposed", v.mask_handles[5])
      .field_bool("lifetime_fault_observed", v.lifetime_fault)
      .field_bool("suite_leases_balanced", v.suites_balanced)
      .field_bool("suite_lease_warning", !v.suites_balanced)
      .field_int("suite_acquires", v.suites[0])
      .field_int("suite_releases", v.suites[1])
      .raw_fragment(v.missing_suites_json)
      .field_int("live_suite_lease_count", v.suites[2])
      .field_int("live_suite_reference_count", v.suites[3])
      .field("live_suite_leases", v.live_suite_leases)
      .field_bool("suite_fault_observed", v.suite_fault)
      .field_bool("handle_lifetimes_balanced", v.handles_balanced)
      .field_int("handles_created", v.handles[0])
      .field_int("handles_disposed", v.handles[1])
      .field_int("arbitrary_copy_calls", v.arbitrary[0])
      .field_int("arbitrary_dispose_calls", v.arbitrary[1])
      .field_int("arbitrary_print_calls", v.arbitrary[2])
      .field_int("arbitrary_print_failures", v.arbitrary[3])
      .field_int("arbitrary_roundtrip_calls", v.arbitrary[4])
      .field_int("arbitrary_roundtrip_failures", v.arbitrary[5])
      .field_int("arbitrary_scan_calls", v.arbitrary[6])
      .field_int("arbitrary_scan_failures", v.arbitrary[7])
      .field_int("arbitrary_compare_disagreements", v.arbitrary[8])
      .field_int("arbitrary_new_calls", v.arbitrary[9])
      .field_int("arbitrary_interpolation_calls", v.arbitrary[10])
      .field_int("arbitrary_interpolation_failures", v.arbitrary[11])
      .field_double("arbitrary_interpolation_amount",
                    v.arbitrary_interpolation_amount)
      .field_int("invalid_arbitrary_operations", v.arbitrary[12])
      .field_int("automatic_pre_render_handle_disposals", v.handle_details[0])
      .field_int("handle_locks", v.handle_details[1])
      .field_int("handle_unlocks", v.handle_details[2])
      .field_int("live_handle_count", v.handle_details[3])
      .field_int("live_handle_bytes", v.handle_details[4])
      .field_int("invalid_handle_operations", v.handle_details[5])
      .field_bool("handle_fault_observed", v.handle_fault)
      .field_bool("world_fault_observed", v.world_fault)
      .raw_fragment(plugin_world_reclamation_json())
      .field_bool("world_lifetimes_balanced", v.worlds_balanced)
      .field_int("worlds_created", v.worlds[0])
      .field_int("worlds_disposed", v.worlds[1])
      .field_int("live_world_count", v.worlds[2])
      .field_int("live_world_bytes", v.worlds[3])
      .field_int("invalid_world_operations", v.worlds[4])
      .field_bool("gpu_memory_lifetimes_balanced", v.gpu_balanced)
      .field_int("gpu_allocations_created", v.gpu_allocations[0])
      .field_int("gpu_allocations_freed", v.gpu_allocations[1])
      .field_int("live_gpu_allocation_count", v.gpu_allocations[2])
      .field_int("live_gpu_memory_bytes", v.gpu_allocations[3])
      .field_int("gpu_exclusive_access_depth", v.gpu_allocations[4])
      .field_int("invalid_gpu_memory_operations", v.gpu_allocations[5]);
}

void append_smart_faults(ReportSnapshot& report, const SmartReport::Faults& v) {
  JsonWriter w(report.stream(), /*needs_comma=*/true);
  w.field_bool("cuda_context_used", v.cuda[0] > 0)
      .field_int("cuda_upload_bytes", v.cuda[0])
      .field_int("cuda_download_bytes", v.cuda[1])
      .field_int("cuda_sync_failures", v.cuda[2])
      .field_int("cuda_device_count", v.cuda[3])
      .field_int("cuda_device_index", v.cuda[4])
      .field_bool("opencl_context_used", v.opencl[0] > 0)
      .field_int("opencl_upload_bytes", v.opencl[0])
      .field_int("opencl_download_bytes", v.opencl[1])
      .field_int("opencl_sync_failures", v.opencl[2])
      .field_int("opencl_device_count", v.opencl[3])
      .field_int("opencl_device_index", v.opencl[4])
      .field_bool("directx_context_used", v.directx_context_used)
      .field_int("directx_device_count", v.directx[0])
      .field_int("directx_device_index", v.directx[1])
      .field_int("directx_upload_bytes", v.directx[2])
      .field_int("directx_download_bytes", v.directx[3])
      .field_int("directx_sync_failures", v.directx[4])
      .field_bool("pixel_format_fault_observed", v.pixel_format_fault)
      .field_int("pixel_format_add_calls", v.pixel_format[0])
      .field_int("pixel_format_clear_calls", v.pixel_format[1])
      .field_int("supported_pixel_format_count", v.pixel_format[2])
      .field_int("invalid_pixel_format_operations", v.pixel_format[3])
      .field_bool("outline_fault_observed", v.faults[0])
      .field_int("outline_mutations", v.operations[0])
      .field_int("invalid_outline_operations", v.operations[1])
      .field_bool("mask_attribute_fault_observed", v.faults[1])
      .field_int("mask_mutations", v.operations[2])
      .field_int("invalid_mask_operations", v.operations[3])
      .field_bool("stream_metadata_fault_observed", v.faults[2])
      .field_int("stream_metadata_queries", v.operations[4])
      .field_int("stream_duplicates", v.operations[5])
      .field_int("invalid_stream_operations", v.operations[6])
      .field_bool("keyframe_fault_observed", v.faults[3])
      .field_int("keyframe_mutations", v.operations[7])
      .field_int("invalid_keyframe_operations", v.operations[8])
      .field_bool("dynamic_stream_fault_observed", v.faults[4])
      .field_int("dynamic_stream_queries", v.operations[9])
      .field_int("dynamic_stream_mutations", v.operations[10])
      .field_int("invalid_dynamic_stream_operations", v.operations[11])
      .field_bool("aegp_memory_fault_observed", v.faults[5])
      .field_int("aegp_memory_created", v.aegp_memory[0])
      .field_int("aegp_memory_freed", v.aegp_memory[1])
      .field_int("live_aegp_memory_handles", v.aegp_memory[2])
      .field_int("live_aegp_memory_bytes", v.aegp_memory[3])
      .field_int("invalid_aegp_memory_operations", v.aegp_memory[4]);
}

void append_smart_session(ReportSnapshot& report, const SmartReport::Session& v) {
  JsonWriter w(report.stream(), /*needs_comma=*/true);
  w.field_bool("session_mode", true)
      .field_int("session_frames_attempted", v.frames_attempted)
      .field_int("session_sequence_setup_error", v.sequence_setup_error)
      .field_int("session_sequence_setdown_error", v.sequence_setdown_error)
      .field_int("session_render_error", v.render_error)
      .field_bool("session_protocol_violation", v.protocol_violation)
      .field_bool("session_invariant_failure", v.invariant_failure);
}

void append_gpu_diagnostics(ReportSnapshot& report, const GpuDiagnosticsSnapshot& value) {
  JsonWriter w(report.stream(), /*needs_comma=*/true);
  w.field_bool("gpu_memory_lifetimes_balanced", value.memory_lifetimes_balanced)
      .field_bool("cuda_context_used", value.cuda_context_used)
      .field_int("cuda_upload_bytes", value.cuda[0])
      .field_int("cuda_download_bytes", value.cuda[1])
      .field_int("cuda_sync_failures", value.cuda[2])
      .field_int("cuda_device_count", value.cuda[3])
      .field_int("cuda_device_index", value.cuda[4])
      .field_bool("opencl_context_used", value.opencl_context_used)
      .field_int("opencl_upload_bytes", value.opencl[0])
      .field_int("opencl_download_bytes", value.opencl[1])
      .field_int("opencl_sync_failures", value.opencl[2])
      .field_int("opencl_device_count", value.opencl[3])
      .field_int("opencl_device_index", value.opencl[4])
      .field_bool("directx_context_used", value.directx_context_used)
      .field_int("directx_device_count", value.directx[0])
      .field_int("directx_device_index", value.directx[1])
      .field_int("directx_upload_bytes", value.directx[2])
      .field_int("directx_download_bytes", value.directx[3])
      .field_int("directx_sync_failures", value.directx[4])
      .field_int("gpu_allocations_created", value.allocations[0])
      .field_int("gpu_allocations_freed", value.allocations[1])
      .field_int("live_gpu_allocation_count", value.allocations[2])
      .field_int("live_gpu_memory_bytes", value.allocations[3])
      .field_int("gpu_exclusive_access_depth", value.allocations[4])
      .field_int("invalid_gpu_memory_operations", value.allocations[5]);
}

void append_seh_diagnostics(ReportSnapshot& report, const SehDiagnosticsSnapshot& value) {
  JsonWriter w(report.stream(), /*needs_comma=*/true);
  w.field_uint("last_seh_exception_code", value.code)
      .field_uint("last_seh_exception_address", value.address)
      .field_preescaped("last_seh_exception_module", value.escaped_module)
      .field_preescaped("last_seh_selector", value.escaped_selector)
      .field_preescaped("missing_dependency", value.escaped_missing_dependency)
      .field_int("last_seh_error", value.error);
}

void append_classic_subsystems(
    ReportSnapshot& report, const ClassicSubsystemDiagnostics& value) {
  JsonWriter w(report.stream(), /*needs_comma=*/true);
  w.field_bool("suite_leases_balanced", value.suite_balanced)
      .field_bool("suite_lease_warning", !value.suite_balanced)
      .field_int("suite_acquires", value.suite_counts[0])
      .field_int("suite_releases", value.suite_counts[1])
      .raw_fragment(value.missing_suites_json)
      .field_int("live_suite_lease_count", value.suite_counts[2])
      .field_int("live_suite_reference_count", value.suite_counts[3])
      .field("live_suite_leases", value.live_suite_leases)
      .field_bool("suite_fault_observed", value.suite_fault)
      .field_bool("handle_lifetimes_balanced", value.handle_balanced)
      .field_bool("pf_path_lifetimes_balanced", value.path_balanced)
      .field_int("pf_path_checkout_calls", value.path_counts[0])
      .field_int("pf_path_checkin_calls", value.path_counts[1])
      .field_int("pf_path_mask_calls", value.path_counts[2])
      .field_int("pf_path_preps_created", value.path_counts[3])
      .field_int("pf_path_preps_disposed", value.path_counts[4])
      .field_int("invalid_pf_path_operations", value.path_counts[5])
      .field_int("pf_path_reject_reason", value.path_counts[6])
      .field_int("pf_path_absent_checkouts", value.path_counts[8])
      .field_int("pf_path_absent_checkins", value.path_counts[9]);
  field_double_array(w, "pf_path_last_feather", value.path_feather);
  w.field_double("pf_path_last_opacity", value.path_opacity)
      .field_int("pf_path_last_quality", value.path_quality);
  field_int_array(w, "pf_path_last_bounds", value.path_bounds);
  const auto world_stats = aexcompat::world_registry::statistics();
  w.field_int("handles_created", value.handles[0])
      .field_int("handles_disposed", value.handles[1])
      .field_int("arbitrary_copy_calls", value.arbitrary[0])
      .field_int("arbitrary_dispose_calls", value.arbitrary[1])
      .field_int("arbitrary_print_calls", value.arbitrary[2])
      .field_int("arbitrary_print_failures", value.arbitrary[3])
      .field_int("arbitrary_roundtrip_calls", value.arbitrary[4])
      .field_int("arbitrary_roundtrip_failures", value.arbitrary[5])
      .field_int("arbitrary_scan_calls", value.arbitrary[6])
      .field_int("arbitrary_scan_failures", value.arbitrary[7])
      .field_int("arbitrary_compare_disagreements", value.arbitrary[8])
      .field_int("arbitrary_new_calls", value.arbitrary[9])
      .field_int("arbitrary_interpolation_calls", value.arbitrary[10])
      .field_int("arbitrary_interpolation_failures", value.arbitrary[11])
      .field_double("arbitrary_interpolation_amount",
                    value.arbitrary_interpolation_amount)
      .field_int("invalid_arbitrary_operations", value.arbitrary[12])
      .raw_fragment(plugin_world_reclamation_json())
      .field_bool("world_lifetimes_balanced", value.world_balanced)
      .field_int("worlds_created", value.worlds[0])
      .field_int("worlds_disposed", value.worlds[1])
      .field_uint("live_world_count", world_stats.live_count)
      .field_uint("live_world_bytes", world_stats.live_bytes)
      .field_uint("invalid_world_operations", world_stats.invalid_operations)
      .field_bool("receipt_lifetimes_balanced", value.receipt_balanced)
      .field_int("receipts_created", value.receipts[0])
      .field_int("receipts_checked_in", value.receipts[1])
      .field_int("live_receipts", value.receipts[2])
      .field_int("live_receipt_bytes", value.receipts[3])
      .field_int("invalid_receipt_operations", value.receipts[4])
      .field_bool("async_layer_requests_balanced", value.async_balanced)
      .field_int("async_layer_requests_created", value.async[0])
      .field_int("async_layer_requests_completed", value.async[1])
      .field_int("async_layer_requests_canceled", value.async[2])
      .field_int("async_layer_callback_failures", value.async[3])
      .field_int("async_layer_callback_exceptions", value.async[4])
      .field_int("live_async_layer_requests", value.async[5])
      .field_int("async_layer_reserved_bytes", value.async[6]);
}

void emit(const ReportSnapshot& snapshot, std::ostream& output) {
  output << snapshot.json();
}

}  // namespace aexcompat::worker_render_report

// Suite registry accounting and the JSON escape helper stay owned by the
// worker entry; the diagnostics builders below read them through these
// cross-TU declarations.
namespace aexcompat::l2_detail {
std::string escape(const std::string&);
uint32_t suite_acquire_count();
uint32_t suite_release_count();
std::size_t live_suite_lease_count();
uint32_t live_suite_reference_count();
bool suite_leases_balanced();
std::string missing_suites_report_json();
std::string unsupported_suite_calls_report_json();
std::string suite_timeline_report_json();
std::string live_suite_lease_summary();
}  // namespace aexcompat::l2_detail

namespace aexcompat::worker_render_report {

namespace gpu_transport = aexcompat::gpu_runtime::memory_world_transport;
namespace opencl = aexcompat::gpu_runtime::opencl;
namespace directx_backend = aexcompat::gpu_runtime::directx_backend;

GpuDiagnosticsSnapshot capture_gpu_diagnostics() {
  const auto& directx = directx_backend::diagnostics();
  const auto i64 = [](auto value) { return static_cast<int64_t>(value); };
  return {
      gpu_transport::gpu_memory_lifetimes_balanced(), gpu_transport::cuda_upload_bytes > 0,
      {i64(gpu_transport::cuda_upload_bytes), i64(gpu_transport::cuda_download_bytes),
       i64(gpu_transport::cuda_sync_failures),
       i64(gpu_transport::last_cuda_device_count), i64(gpu_transport::last_cuda_device_index)},
      gpu_transport::opencl_upload_bytes > 0,
      {i64(gpu_transport::opencl_upload_bytes), i64(gpu_transport::opencl_download_bytes),
       i64(gpu_transport::opencl_sync_failures),
       i64(opencl::last_device_count()), i64(opencl::last_device_index())},
      directx.context_used,
      {i64(directx.device_count), i64(directx.device_index), i64(directx.upload_bytes),
       i64(directx.download_bytes), i64(directx.sync_failures)},
      {i64(gpu_transport::allocations_created), i64(gpu_transport::allocations_freed),
       i64(gpu_transport::live_allocation_count()), i64(gpu_transport::live_memory_bytes()),
       i64(gpu_transport::exclusive_access_depth()),
       i64(gpu_transport::invalid_memory_operations)}};
}

SehDiagnosticsSnapshot capture_seh_diagnostics() {
  auto& telemetry = worker_runtime::selector_dispatch_telemetry();
  return {telemetry.seh_code, telemetry.seh_address,
          l2_detail::escape(telemetry.seh_module), l2_detail::escape(telemetry.selector),
          l2_detail::escape(telemetry.missing_dependency),
          telemetry.error};
}

ClassicSubsystemDiagnostics capture_classic_subsystems() {
  const auto i64 = [](auto value) { return static_cast<int64_t>(value); };
  const auto& handle_stats = worker_runtime::handles::statistics();
  const auto& world_stats = aexcompat::world_registry::statistics();
  const auto& receipt_stats = aexcompat::render_receipts::statistics();
  const auto path = aexcompat::pf_path_runtime::snapshot();
  const auto& arbitrary = worker_runtime::parameters::state().arbitrary;
  return {
      l2_detail::suite_leases_balanced(),
      {i64(l2_detail::suite_acquire_count()), i64(l2_detail::suite_release_count()),
       i64(l2_detail::live_suite_lease_count()),
       i64(l2_detail::live_suite_reference_count())},
      l2_detail::missing_suites_report_json() +
          l2_detail::unsupported_suite_calls_report_json() +
          // The positive counterpart to the line above: which BEE facade slots
          // a plug-in actually took, and whether the facade was handed out at
          // all. Without it an empty `unsupported_suite_calls` cannot tell
          // "the facade held" from "nothing reached it" (issue #1264).
          worker_runtime::bee_facade::report_json() +
          l2_detail::suite_timeline_report_json() +
          worker_runtime::suite_call_slot_probe::report_json(),
      l2_detail::live_suite_lease_summary(),
      // #1182 (owner-directed): a rejected suite release - the plug-in releasing
      // a suite it never acquired (Basic_Text/Path_Text/Numbers release "PF Param
      // Utils Suite" v3 without acquiring it) - is contained by the registry as a
      // no-op that returns rejection and touches no host state, so it cannot
      // corrupt anything. It is recorded in the suite_timeline (result != 0) as a
      // reproducible diagnostic and counted below, but it is a benign warning, not
      // a session-failing fault. Handle and world double-dispose faults are
      // separate fields and stay fail-closed.
      false,
      worker_runtime::handles::handle_lifetimes_balanced(),
      aexcompat::pf_path_runtime::lifetimes_balanced(),
      {i64(path.checkout_calls), i64(path.checkin_calls), i64(path.mask_calls),
       i64(path.preps_created), i64(path.preps_disposed),
       i64(path.invalid_operations), i64(path.reject_reason), i64(path.live_preps),
       i64(path.absent_checkouts), i64(path.absent_checkins)},
      {path.last_feather_x, path.last_feather_y}, path.last_opacity,
      i64(path.last_quality),
      {i64(path.last_bounds[0]), i64(path.last_bounds[1]),
       i64(path.last_bounds[2]), i64(path.last_bounds[3])},
      {i64(handle_stats.created), i64(handle_stats.disposed)},
      {i64(arbitrary.copy_calls), i64(arbitrary.dispose_calls), i64(arbitrary.print_calls),
       i64(arbitrary.print_failures), i64(arbitrary.roundtrip_calls),
       i64(arbitrary.roundtrip_failures), i64(arbitrary.scan_calls),
       i64(arbitrary.scan_failures), i64(arbitrary.compare_disagreements),
       i64(arbitrary.new_calls), i64(arbitrary.interpolation_calls),
       i64(arbitrary.interpolation_failures), i64(arbitrary.invalid_operations), 0, 0},
      arbitrary.last_interpolation_amount,
      aexcompat::world_registry::lifetimes_balanced(),
      {i64(world_stats.created), i64(world_stats.disposed)},
      aexcompat::render_receipts::lifetimes_balanced(),
      {i64(receipt_stats.created), i64(receipt_stats.checked_in), i64(receipt_stats.live_count),
       i64(receipt_stats.live_bytes), i64(receipt_stats.invalid_operations)},
      aexcompat::aegp_async_layer::balanced(),
      {i64(aexcompat::aegp_async_layer::diagnostics().created),
       i64(aexcompat::aegp_async_layer::diagnostics().completed),
       i64(aexcompat::aegp_async_layer::diagnostics().canceled),
       i64(aexcompat::aegp_async_layer::diagnostics().callback_failures),
       i64(aexcompat::aegp_async_layer::diagnostics().callback_exceptions),
       i64(aexcompat::aegp_async_layer::diagnostics().live),
       i64(aexcompat::aegp_async_layer::diagnostics().reserved_bytes)}};
}

}  // namespace aexcompat::worker_render_report
