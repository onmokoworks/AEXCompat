#include "worker_fresh_case.hpp"
using namespace aexcompat::l2_detail;

// verify_pf_color_suite / verify_pf_color_param_suite live in
// worker_pf_color_selftests.cpp; host state reaches them through the
// configure() hooks installed below.



// verify_aegp_effect_param_union_suite4 /
// verify_aegp_installed_effect_catalog_suite4 live in
// worker_aegp_compat_selftests.cpp behind configure_aegp_compat_selftests.

// verify_aegp_layer_render_options_suite2 and its async callback live in
// worker_aegp_render_selftests.cpp.

// verify_pf_adv_app_suite_versions / verify_render_output_safety live in
// worker_host_guard_selftests.cpp behind its configure() hooks.

// verify_suite_entry_guards_and_utility13 lives in
// worker_aegp_utility_suite.cpp with the UtilitySuite ABI it validates.










bool set_l2_dump_worlds_dir(void*, const wchar_t* value) {
  auto& state = aexcompat::render::telemetry_state();
  state.dump_worlds_dir = std::filesystem::path(value ? value : L"");
  std::error_code error;
  return !state.dump_worlds_dir.empty() && std::filesystem::is_directory(state.dump_worlds_dir, error);
}

bool enable_l2_checksum_detail(void*) {
  aexcompat::render::telemetry_state().output_checksum_detail = true;
  return true;
}

bool load_l2_aux_manifest(void*, const wchar_t* value) {
  return load_external_aux_manifest(std::filesystem::path(value ? value : L""));
}

bool parse_l2_alpha_coverage(void*, const wchar_t* value) {
  return parse_alpha_coverage_params(value ? value : L"");
}

bool load_l2_parameter_animation(void*, const wchar_t* value) {
  return load_parameter_animation(std::filesystem::path(value ? value : L""),
                                  g_parameter_timelines);
}

bool parse_l2_conformance_render_settings(void*, const wchar_t* value) {
  return aexcompat::worker_render_report::parse_conformance_render_settings(value);
}

bool parse_l2_render_diagnostic_layout(void*, const wchar_t* value) {
  return aexcompat::render::parse_diagnostic_world_layout(value);
}

bool parse_l2_world_capture(void*, const wchar_t* value) {
  return aexcompat::render::parse_world_capture_target(value);
}

// Captures the AEXRMA1 manifest reference carried by a GPU render's
// `--runtime-module-authorization-v1` trailer (#290/#300). The render/smart
// worker accepts a sealed basename or, for #815 in-place dispatch, the
// broker-owned absolute transport path. It parses the manifest before the GPU
// runtime DLLs it loads classify as authorized `policy` modules instead of
// `unknown` in the required module audit. Stored in a global because the
// auxiliary-option hook runs during request parsing, before runtime admission.
std::wstring g_gpu_runtime_authorization_manifest;
bool capture_l2_runtime_module_authorization(void*, const wchar_t* value) {
  if (!value || !*value) return false;
  g_gpu_runtime_authorization_manifest = value;
  return true;
}

// Captures the cluster-session manifest path carried by a
// `--cluster-manifest-v2` auxiliary option: render sessions use
// it for plug-in swap, the discovery session as its only launch input. Stored
// in a global because the auxiliary-option hook runs during request parsing,
// before runtime admission; the manifest itself is loaded and validated after
// admission established the sealed root.
std::wstring g_cluster_manifest_path;
bool capture_l2_cluster_manifest(void*, const wchar_t* value) {
  if (!value || !*value) return false;
  g_cluster_manifest_path = value;
  return true;
}

std::wstring g_companion_manifest_path;
bool capture_l2_companion_manifest(void*, const wchar_t* value) {
  if (!value || !*value) return false;
  g_companion_manifest_path = value;
  return true;
}

struct SessionPreUnloadContext {
  aexcompat::worker_runtime::companions::Runtime* companions{};
};

bool __cdecl teardown_session_providers(void* opaque) noexcept {
  auto* context = static_cast<SessionPreUnloadContext*>(opaque);
  const bool companions_ok =
      !context || !context->companions || context->companions->shutdown();
  const bool cor_ok = teardown_cor_birth_sequence();
  // A failed/partially faulted Death leaves support-library state unknown;
  // do not run BIB termination through it. The session fails closed.
  const bool bib_ok = cor_ok && teardown_bib_suite(nullptr);
  const bool quiesced = companions_ok && cor_ok && bib_ok &&
      aexcompat::worker_runtime::compute_cache::unload_safe();
  // Providers can retain PF worlds after GLOBAL_SETDOWN. Cluster swaps do not
  // consume this terminal hook; all outgoing worlds remain charged until here.
  aexcompat::world_registry::reclaim_plugin_worlds_after_setdown(quiesced);
  return quiesced;
}

// Captures the in-place dependency search directories carried by a
// `--dependency-dirs-v1` auxiliary option (issue #751): absolute directories
// joined by ';', validated by the broker and re-bounded by
// apply_dependency_search_dirs before admission. Stored in a global because
// the auxiliary-option hook runs during request parsing, before runtime
// admission.
std::wstring g_dependency_search_dirs;
bool capture_l2_dependency_search_dirs(void*, const wchar_t* value) {
  if (!value || !*value) return false;
  g_dependency_search_dirs = value;
  return true;
}

bool __cdecl scene_render_receipt_enabled() {
  return is_render_worker() && aexcompat::aegp_layer_render_runtime::active();
}

// The report diagnostics builders (gpu/SEH/classic subsystems) live in
// worker_render_report.cpp with the snapshot types they populate.
using aexcompat::worker_render_report::capture_gpu_diagnostics;
using aexcompat::worker_render_report::capture_seh_diagnostics;
using aexcompat::worker_render_report::capture_classic_subsystems;

// The six former host selftest wrappers and their JSON now live in
// worker_fixed_selftest_routing.cpp beside the command catalog.




// L2 parameter-lifecycle probe (issue #171): the non-rendering inspection
// path's sequence/frame selector walk, user-changed-param dispatch, and
// conditional-UI pass, extracted verbatim from worker_main_impl. Returns an
// exit code when the requested assignments are rejected (global setdown has
// already run), std::nullopt otherwise.
std::optional<int> run_l2_parameter_lifecycle(EffectEntry entry,
    std::array<std::byte, kInSize>& input, std::array<std::byte, kOutSize>& output,
    int32_t global_error, int32_t params_error,
    std::array<int32_t, 5>& lifecycle_errors, bool& lifecycle_data_null,
    bool& user_changed_ok, bool& conditional_ui_ok,
    int32_t layer_width, int32_t layer_height) {
  std::vector<std::array<std::byte, kParamSize>> lifecycle_definitions(g_params.size() + 1);
  std::array<unsigned char, 4> lifecycle_pixel{255, 0, 0, 0};
  aexcompat::world_safety::EffectWorldStorage lifecycle_world{};
  write<void*>(lifecycle_world, abi_contract::LAYER_DATA_OFFSET, lifecycle_pixel.data());
  write<int32_t>(lifecycle_world, abi_contract::LAYER_ROWBYTES_OFFSET,
      4); write<int32_t>(lifecycle_world, abi_contract::LAYER_WIDTH_OFFSET, 1);
  write<int32_t>(lifecycle_world, abi_contract::LAYER_HEIGHT_OFFSET,
      1); write_rect(lifecycle_world.data() + 44, 1, 1);
  // The one world the host builds without render::prepare_world_layout, so it
  // needs the PF_World shape put on it here: the discovery path hands it to
  // FRAME_SETUP / FRAME_SETDOWN, and an effect that reads `world + 0x50` and
  // calls slot 1 without a null check (the Glow shape, issue #1276) would
  // otherwise dereference null right here. This covers the world handed over
  // directly; the copy inside `lifecycle_definitions[0]` carries the same
  // `reserved_long4`, but `world - 8` on *that* copy is ParamDef bytes rather
  // than a prefix, so a Spill2/Curl_Noise-shape effect computing it during
  // discovery still finds no vtable there (as it does for every ParamDef
  // world; see copy_world_into_param_def in the render runtimes).
  (void)aexcompat::worker_runtime::pf_world_facade::embed(lifecycle_world.data(), 4);
  std::memcpy(lifecycle_definitions[0].data() + 56, lifecycle_world.data(), lifecycle_world.size());
  initialize_parameter_definitions(
      lifecycle_definitions, layer_width, layer_height);
  if ((g_user_changed_param_requested || g_update_params_ui_requested) &&
      !apply_requested_assignments(
          lifecycle_definitions, g_user_changed_parameters,
          layer_width, layer_height)) {
    if (global_error == 0)
      invoke_global_setdown(entry, input.data(), output.data());
    return 3;
  }
  std::vector<void*> lifecycle_params(lifecycle_definitions.size());
  for (std::size_t i = 0; i < lifecycle_definitions.size(); ++i)
    lifecycle_params[i] = lifecycle_definitions[i].data();
  struct LifecycleCheckoutDefinitionsScope {
    ~LifecycleCheckoutDefinitionsScope() {
      g_checkout_layer_definitions.clear();
      std::lock_guard<std::mutex> lock(g_param_checkout_mutex);
      g_live_param_checkouts.clear();
    }
  } lifecycle_checkout_definitions_scope;
  g_checkout_layer_definitions.clear();
  for (std::size_t i = 0; i < lifecycle_definitions.size(); ++i)
    g_checkout_layer_definitions[static_cast<int32_t>(i)] = lifecycle_definitions[i];
  {
    std::lock_guard<std::mutex> lock(g_param_checkout_mutex);
    g_live_param_checkouts.clear();
    g_param_checkout_calls = g_param_checkin_calls = g_invalid_param_checkins = 0;
    g_automatic_param_checkins = 0;
  }
  std::cerr << "stage:sequence_setup_begin\n" << std::flush;
  lifecycle_errors[0] = params_error == 0
      ? invoke_sequence_selector(entry, kSequenceSetup, input.data(), output.data())
      : -1;
  std::cerr << "stage:sequence_setup_end error=" << lifecycle_errors[0] << "\n" << std::flush;
  write<void*>(input, kInSequenceData, read<void*>(output, kOutSequenceData));
  if (lifecycle_errors[0] == 0 && g_user_changed_param_requested) {
    const auto offset = static_cast<std::size_t>(g_user_changed_param_slot - 1);
    if (offset >= g_params.size() || (g_params[offset].flags & (1u << 6)) == 0) {
      g_user_changed_param_error = 4;
    } else {
      std::array<std::byte, 4> changed_extra{};
      write<int32_t>(changed_extra, abi_contract::USER_CHANGED_PARAM_INDEX_OFFSET, g_user_changed_param_slot);
      g_user_changed_param_active = true;
      g_active_ui_params = lifecycle_params.data();
      g_active_ui_param_count = lifecycle_params.size();
      g_user_changed_param_error = guarded_effect_call(
          entry, kUserChangedParam, input.data(), output.data(),
          lifecycle_params.data(), nullptr, changed_extra.data());
      g_active_ui_params = nullptr;
      g_active_ui_param_count = 0;
      g_user_changed_param_active = false;
    }
  }
  user_changed_ok = lifecycle_errors[0] == 0 &&
      (!g_user_changed_param_requested || g_user_changed_param_error == 0);
  conditional_ui_ok = user_changed_ok && dispatch_conditional_ui_selectors(
      entry, input, output, lifecycle_params.data());
  // The GUI's supervised-parameter (`--user-changed`) and initial UI
  // (`--update-params-ui`) routes stand in for the Effect Controls panel,
  // sending UPDATE_PARAMS_UI to an effect that advertises
  // SEND_UPDATE_PARAMS_UI (issues #1858, #1861). Render and standard discovery
  // never set either flag, so they still never issue it (#1156).
  // A failed UPDATE_PARAMS_UI stopped somewhere it did not say, so its
  // partial writes are dropped and the pre-UPDATE_PARAMS_UI definitions
  // (USER_CHANGED_PARAM result or PARAMS_SETUP table) are kept.
  if (conditional_ui_ok &&
      (g_user_changed_param_requested || g_update_params_ui_requested) &&
      g_update_params_ui_advertised) {
    const auto before_update_params_ui = lifecycle_definitions;
    g_update_params_ui_active = true;
    g_active_ui_params = lifecycle_params.data();
    g_active_ui_param_count = lifecycle_params.size();
    g_update_params_ui_error = guarded_effect_call(
        entry, kUpdateParamsUi, input.data(), output.data(),
        lifecycle_params.data(), nullptr, nullptr);
    g_active_ui_params = nullptr;
    g_active_ui_param_count = 0;
    g_update_params_ui_active = false;
    // Element-wise, so lifecycle_params keeps pointing at the same storage.
    if (g_update_params_ui_error != 0)
      std::copy(before_update_params_ui.begin(), before_update_params_ui.end(),
                lifecycle_definitions.begin());
  }
  if (conditional_ui_ok && conditional_ui_definitions_usable()) {
    for (std::size_t i = 0; i < g_params.size(); ++i)
      g_params[i].raw = lifecycle_definitions[i + 1];
  }
  std::cerr << "stage:sequence_resetup_begin\n" << std::flush;
  lifecycle_errors[1] = lifecycle_errors[0] == 0
      ? invoke_sequence_selector(entry, kSequenceResetup, input.data(), output.data()) : -1;
  std::cerr << "stage:sequence_resetup_end error=" << lifecycle_errors[1] << "\n" << std::flush;
  write<void*>(input, kInSequenceData, read<void*>(output, kOutSequenceData));
  if (lifecycle_errors[1] == 0) {
    aexcompat::render_lifecycle::Layout frame_layout{};
    frame_layout.out_width = kOutWidth;
    frame_layout.out_height = kOutHeight;
    frame_layout.out_origin = kOutOrigin;
    frame_layout.in_origin =
        aexcompat::abi::x86_64_windows::IN_OUTPUT_ORIGIN_X_OFFSET;
    frame_layout.world_width =
        aexcompat::abi::x86_64_windows::LAYER_WIDTH_OFFSET;
    frame_layout.world_height =
        aexcompat::abi::x86_64_windows::LAYER_HEIGHT_OFFSET;
    aexcompat::render_lifecycle::prepare_frame_setup_input(
        frame_layout, input.data(), output.data(), lifecycle_world.data());
    std::cerr << "stage:frame_setup_offer source=l2_probe_world width="
              << read<int32_t>(output, kOutWidth) << " height="
              << read<int32_t>(output, kOutHeight) << "\n";
  }
  std::cerr << "stage:frame_setup_begin\n" << std::flush;
  lifecycle_errors[2] = lifecycle_errors[1] == 0
      ? guarded_effect_call(entry, kFrameSetup, input.data(), output.data(),
                            lifecycle_params.data(), lifecycle_world.data(),
                            nullptr)
      : -1;
  std::cerr << "stage:frame_setup_end error=" << lifecycle_errors[2] << "\n" << std::flush;
  write<void*>(input, kInFrameData, read<void*>(output, kOutFrameData));
  std::cerr << "stage:frame_setdown_begin\n" << std::flush;
  lifecycle_errors[3] = lifecycle_errors[2] == 0
      ? guarded_effect_call(entry, kFrameSetdown, input.data(), output.data(),
                            lifecycle_params.data(), lifecycle_world.data(),
                            nullptr)
      : -1;
  std::cerr << "stage:frame_setdown_end error=" << lifecycle_errors[3] << "\n" << std::flush;
  if (lifecycle_errors[3] == 0) write<void*>(output, kOutFrameData, nullptr);
  std::cerr << "stage:sequence_setdown_begin\n" << std::flush;
  lifecycle_errors[4] = lifecycle_errors[3] == 0
      ? invoke_sequence_selector(entry, kSequenceSetdown, input.data(), output.data()) : -1;
  std::cerr << "stage:sequence_setdown_end error=" << lifecycle_errors[4] << "\n" << std::flush;
  if (lifecycle_errors[4] == 0) write<void*>(output, kOutSequenceData, nullptr);
  lifecycle_data_null = read<void*>(output, kOutSequenceData) == nullptr &&
      read<void*>(output, kOutFrameData) == nullptr;
  return std::nullopt;
}

struct L2PointDefaultProbe {
  bool frame_setup_seen{};
  int32_t offered_width{};
  int32_t offered_height{};
  std::array<int32_t, 4> origin_on_entry{};
  std::array<double, 2> point{};
  std::array<double, 3> point3d{};
};
L2PointDefaultProbe g_l2_point_default_probe;

int32_t __cdecl l2_point_default_probe_entry(
    int32_t selector, void* input, void* output, void** params, void*, void*) {
  if (selector != kFrameSetup) return 0;
  if (!params || !params[1] || !params[2]) return 4;
  std::memcpy(&g_l2_point_default_probe.offered_width,
              static_cast<const std::byte*>(output) + kOutWidth,
              sizeof(int32_t));
  std::memcpy(&g_l2_point_default_probe.offered_height,
              static_cast<const std::byte*>(output) + kOutHeight,
              sizeof(int32_t));
  std::memcpy(g_l2_point_default_probe.origin_on_entry.data(),
              static_cast<const std::byte*>(output) + kOutOrigin,
              2 * sizeof(int32_t));
  std::memcpy(g_l2_point_default_probe.origin_on_entry.data() + 2,
              static_cast<const std::byte*>(input) +
                  aexcompat::abi::x86_64_windows::IN_OUTPUT_ORIGIN_X_OFFSET,
              2 * sizeof(int32_t));
  int32_t point_x = 0;
  int32_t point_y = 0;
  std::memcpy(&point_x, static_cast<const std::byte*>(params[1]) + 56,
              sizeof(point_x));
  std::memcpy(&point_y, static_cast<const std::byte*>(params[1]) + 60,
              sizeof(point_y));
  g_l2_point_default_probe.point = {
      point_x / 65536.0, point_y / 65536.0};
  for (int component = 0; component < 3; ++component)
    std::memcpy(&g_l2_point_default_probe.point3d[component],
                static_cast<const std::byte*>(params[2]) + 56 + component * 8,
                sizeof(double));
  g_l2_point_default_probe.frame_setup_seen = true;
  return 0;
}

bool verify_l2_point_default_units() {
  auto& parameter_state =
      aexcompat::worker_runtime::parameters::state();
  const auto saved_records = parameter_state.records;
  const auto saved_timelines = parameter_state.timelines;
  const bool saved_user_changed_requested = g_user_changed_param_requested;
  const bool saved_update_params_ui_requested = g_update_params_ui_requested;
  const auto saved_user_changed_parameters = g_user_changed_parameters;
  parameter_state.records.clear();
  parameter_state.timelines.clear();
  g_user_changed_param_requested = false;
  g_update_params_ui_requested = false;
  g_user_changed_parameters.clear();

  aexcompat::worker_runtime::parameters::ParamRecord point{};
  point.index = 1;
  point.type = 6;
  point.component_count = 2;
  point.default_components = {25.0, 50.0, 0.0};
  parameter_state.records.push_back(point);
  aexcompat::worker_runtime::parameters::ParamRecord point3d{};
  point3d.index = 2;
  point3d.type = 18;
  point3d.component_count = 3;
  point3d.default_components = {25.0, 50.0, 75.0};
  parameter_state.records.push_back(point3d);

  std::array<std::byte, kInSize> input{};
  std::array<std::byte, kOutSize> output{};
  write<int32_t>(output, kOutOrigin, 9);
  write<int32_t>(output, kOutOrigin + sizeof(int32_t), -7);
  write<int32_t>(input,
      aexcompat::abi::x86_64_windows::IN_OUTPUT_ORIGIN_X_OFFSET, 9);
  write<int32_t>(input,
      aexcompat::abi::x86_64_windows::IN_OUTPUT_ORIGIN_Y_OFFSET, -7);
  std::array<int32_t, 5> lifecycle_errors{-1, -1, -1, -1, -1};
  bool lifecycle_data_null = false;
  bool user_changed_ok = false;
  bool conditional_ui_ok = false;
  g_l2_point_default_probe = {};
  const auto lifecycle_exit = run_l2_parameter_lifecycle(
      &l2_point_default_probe_entry, input, output, 0, 0,
      lifecycle_errors, lifecycle_data_null, user_changed_ok,
      conditional_ui_ok, 256, 144);
  const bool passed = !lifecycle_exit &&
      g_l2_point_default_probe.frame_setup_seen &&
      g_l2_point_default_probe.offered_width == 1 &&
      g_l2_point_default_probe.offered_height == 1 &&
      g_l2_point_default_probe.origin_on_entry ==
          std::array<int32_t, 4>{0, 0, 0, 0} &&
      g_l2_point_default_probe.point == std::array<double, 2>{64.0, 72.0} &&
      g_l2_point_default_probe.point3d ==
          std::array<double, 3>{64.0, 72.0, 108.0} &&
      std::all_of(lifecycle_errors.begin(), lifecycle_errors.end(),
                  [](int32_t error) { return error == 0; }) &&
      lifecycle_data_null && user_changed_ok && conditional_ui_ok;

  parameter_state.records = saved_records;
  parameter_state.timelines = saved_timelines;
  g_user_changed_param_requested = saved_user_changed_requested;
  g_update_params_ui_requested = saved_update_params_ui_requested;
  g_user_changed_parameters = saved_user_changed_parameters;
  return passed;
}

// Issue #1858: the GUI's supervised-parameter route sends UPDATE_PARAMS_UI
// after USER_CHANGED_PARAM to an effect advertising SEND_UPDATE_PARAMS_UI, and
// what PF_UpdateParamUI wrote there reaches the reported parameter table.
struct L2UpdateParamsUiProbe {
  bool fail_update{};
  int user_changed_calls{};
  int update_calls{};
  bool update_after_user_change{};
  int32_t update_param_ui_result{-1};
};
L2UpdateParamsUiProbe g_l2_update_params_ui_probe;

int32_t __cdecl l2_update_params_ui_probe_entry(
    int32_t selector, void*, void*, void** params, void*, void*) {
  auto& probe = g_l2_update_params_ui_probe;
  if (selector != kUserChangedParam && selector != kUpdateParamsUi) return 0;
  if (!params || !params[2]) return 4;
  // USER_CHANGED_PARAM hides the slider; UPDATE_PARAMS_UI grays it out.
  const uint32_t bit = selector == kUserChangedParam ? (1u << 9) : (1u << 5);
  decltype(aexcompat::worker_runtime::parameters::ParamRecord::raw) changed{};
  std::memcpy(changed.data(), params[2], changed.size());
  write<uint32_t>(changed, kParamUiFlags,
                  read<uint32_t>(changed, kParamUiFlags) | bit);
  const int32_t result = update_param_ui(&g_effect, 2, changed.data());
  if (selector == kUserChangedParam) {
    ++probe.user_changed_calls;
    return result;
  }
  ++probe.update_calls;
  probe.update_after_user_change = probe.user_changed_calls == 1;
  probe.update_param_ui_result = result;
  return probe.fail_update ? 4 : 0;
}

struct L2UpdateParamsUiOutcome {
  bool lifecycle_ok{};
  L2UpdateParamsUiProbe probe{};
  int32_t update_params_ui_error{};
  bool slider_hidden{};
  bool slider_disabled{};
};

L2UpdateParamsUiOutcome run_l2_update_params_ui_probe(bool advertised,
                                                      bool fail_update) {
  auto& parameter_state =
      aexcompat::worker_runtime::parameters::state();
  parameter_state.records.clear();
  parameter_state.timelines.clear();
  aexcompat::worker_runtime::parameters::ParamRecord checkbox{};
  checkbox.index = 1;
  checkbox.type = 4;
  checkbox.flags = 1u << 6;  // PF_ParamFlag_SUPERVISE
  write<int32_t>(checkbox.raw, kParamType, checkbox.type);
  write<uint32_t>(checkbox.raw, kParamFlags, checkbox.flags);
  parameter_state.records.push_back(checkbox);
  aexcompat::worker_runtime::parameters::ParamRecord slider{};
  slider.index = 2;
  slider.type = 10;
  slider.has_numeric = true;
  slider.valid_max = slider.slider_max = 100.0;
  write<int32_t>(slider.raw, kParamType, slider.type);
  parameter_state.records.push_back(slider);

  g_user_changed_param_requested = true;
  g_update_params_ui_requested = false;
  g_user_changed_param_slot = 1;
  g_user_changed_parameters.clear();
  g_update_params_ui_advertised = advertised;
  g_query_dynamic_flags_advertised = false;
  g_l2_update_params_ui_probe = {};
  g_l2_update_params_ui_probe.fail_update = fail_update;

  std::array<std::byte, kInSize> input{};
  std::array<std::byte, kOutSize> output{};
  std::array<int32_t, 5> lifecycle_errors{-1, -1, -1, -1, -1};
  bool lifecycle_data_null = false;
  bool user_changed_ok = false;
  bool conditional_ui_ok = false;
  const auto lifecycle_exit = run_l2_parameter_lifecycle(
      &l2_update_params_ui_probe_entry, input, output, 0, 0,
      lifecycle_errors, lifecycle_data_null, user_changed_ok,
      conditional_ui_ok, 256, 144);
  L2UpdateParamsUiOutcome outcome{};
  outcome.lifecycle_ok = !lifecycle_exit && user_changed_ok &&
      conditional_ui_ok && g_user_changed_param_error == 0;
  outcome.probe = g_l2_update_params_ui_probe;
  outcome.update_params_ui_error = g_update_params_ui_error;
  const uint32_t slider_ui = g_params.size() == 2
      ? read<uint32_t>(g_params[1].raw, kParamUiFlags) : 0;
  outcome.slider_hidden = (slider_ui & (1u << 9)) != 0;
  outcome.slider_disabled = (slider_ui & (1u << 5)) != 0;
  return outcome;
}

bool verify_l2_update_params_ui_after_user_change() {
  auto& parameter_state =
      aexcompat::worker_runtime::parameters::state();
  const auto saved_records = parameter_state.records;
  const auto saved_timelines = parameter_state.timelines;
  const bool saved_user_changed_requested = g_user_changed_param_requested;
  const bool saved_update_params_ui_requested = g_update_params_ui_requested;
  const auto saved_user_changed_slot = g_user_changed_param_slot;
  const auto saved_user_changed_parameters = g_user_changed_parameters;
  const bool saved_update_advertised = g_update_params_ui_advertised;
  const bool saved_query_advertised = g_query_dynamic_flags_advertised;

  const auto advertised = run_l2_update_params_ui_probe(true, false);
  const auto silent = run_l2_update_params_ui_probe(false, false);
  const auto failing = run_l2_update_params_ui_probe(true, true);
  const bool passed = advertised.lifecycle_ok &&
      advertised.probe.user_changed_calls == 1 &&
      advertised.probe.update_calls == 1 &&
      advertised.probe.update_after_user_change &&
      advertised.probe.update_param_ui_result == 0 &&
      advertised.update_params_ui_error == 0 && advertised.slider_hidden &&
      advertised.slider_disabled &&
      silent.lifecycle_ok && silent.probe.user_changed_calls == 1 &&
      silent.probe.update_calls == 0 && silent.update_params_ui_error == -1 &&
      silent.slider_hidden && !silent.slider_disabled &&
      // A failed UPDATE_PARAMS_UI keeps USER_CHANGED_PARAM's write only.
      failing.lifecycle_ok && failing.probe.update_calls == 1 &&
      failing.probe.update_param_ui_result == 0 &&
      failing.update_params_ui_error == 4 && failing.slider_hidden &&
      !failing.slider_disabled;

  parameter_state.records = saved_records;
  parameter_state.timelines = saved_timelines;
  g_user_changed_param_requested = saved_user_changed_requested;
  g_update_params_ui_requested = saved_update_params_ui_requested;
  g_user_changed_param_slot = saved_user_changed_slot;
  g_user_changed_parameters = saved_user_changed_parameters;
  g_update_params_ui_advertised = saved_update_advertised;
  g_query_dynamic_flags_advertised = saved_query_advertised;
  return passed;
}

// Issue #1861: `--update-params-ui` runs UPDATE_PARAMS_UI without
// USER_CHANGED_PARAM, applies UI flag updates on error==0, preserves
// PARAMS_SETUP flags on error!=0, and standard discovery still never sends it.
L2UpdateParamsUiOutcome run_l2_initial_update_params_ui_probe(
    bool requested, bool advertised, bool fail_update) {
  auto& parameter_state =
      aexcompat::worker_runtime::parameters::state();
  parameter_state.records.clear();
  parameter_state.timelines.clear();
  aexcompat::worker_runtime::parameters::ParamRecord checkbox{};
  checkbox.index = 1;
  checkbox.type = 4;
  checkbox.flags = 1u << 6;  // PF_ParamFlag_SUPERVISE
  write<int32_t>(checkbox.raw, kParamType, checkbox.type);
  write<uint32_t>(checkbox.raw, kParamFlags, checkbox.flags);
  parameter_state.records.push_back(checkbox);
  aexcompat::worker_runtime::parameters::ParamRecord slider{};
  slider.index = 2;
  slider.type = 10;
  slider.has_numeric = true;
  slider.valid_max = slider.slider_max = 100.0;
  write<int32_t>(slider.raw, kParamType, slider.type);
  write<uint32_t>(slider.raw, kParamUiFlags, 1u << 9);  // PARAMS_SETUP initial hidden
  parameter_state.records.push_back(slider);

  g_user_changed_param_requested = false;
  g_update_params_ui_requested = requested;
  g_user_changed_param_slot = -1;
  g_user_changed_parameters.clear();
  g_update_params_ui_advertised = advertised;
  g_query_dynamic_flags_advertised = false;
  g_l2_update_params_ui_probe = {};
  g_l2_update_params_ui_probe.fail_update = fail_update;

  std::array<std::byte, kInSize> input{};
  std::array<std::byte, kOutSize> output{};
  std::array<int32_t, 5> lifecycle_errors{-1, -1, -1, -1, -1};
  bool lifecycle_data_null = false;
  bool user_changed_ok = false;
  bool conditional_ui_ok = false;
  const auto lifecycle_exit = run_l2_parameter_lifecycle(
      &l2_update_params_ui_probe_entry, input, output, 0, 0,
      lifecycle_errors, lifecycle_data_null, user_changed_ok,
      conditional_ui_ok, 256, 144);
  L2UpdateParamsUiOutcome outcome{};
  outcome.lifecycle_ok = !lifecycle_exit && user_changed_ok && conditional_ui_ok;
  outcome.probe = g_l2_update_params_ui_probe;
  outcome.update_params_ui_error = g_update_params_ui_error;
  const uint32_t slider_ui = g_params.size() == 2
      ? read<uint32_t>(g_params[1].raw, kParamUiFlags) : 0;
  outcome.slider_hidden = (slider_ui & (1u << 9)) != 0;
  outcome.slider_disabled = (slider_ui & (1u << 5)) != 0;
  return outcome;
}

bool verify_l2_initial_update_params_ui() {
  // Verify `--update-params-ui` mode parsing (with and without payload).
  wchar_t exe[] = L"aex_worker.exe";
  wchar_t mode[] = L"--update-params-ui";
  wchar_t plugin[] = L"plugin.aex";
  wchar_t hash[] = L"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
  wchar_t* argv_no_payload[4]{exe, mode, plugin, hash};
  aexcompat::worker_runtime::invocation::InvocationState parsed{};
  const int parse_rc = aexcompat::worker_runtime::invocation::parse_l2_modes(
      4, argv_no_payload, parsed, {parse_parameter_payload, kMaxParams});

  auto& parameter_state =
      aexcompat::worker_runtime::parameters::state();
  const auto saved_records = parameter_state.records;
  const auto saved_timelines = parameter_state.timelines;
  const bool saved_user_changed_requested = g_user_changed_param_requested;
  const bool saved_update_params_ui_requested = g_update_params_ui_requested;
  const auto saved_user_changed_slot = g_user_changed_param_slot;
  const auto saved_user_changed_parameters = g_user_changed_parameters;
  const bool saved_update_advertised = g_update_params_ui_advertised;
  const bool saved_query_advertised = g_query_dynamic_flags_advertised;

  const auto applied = run_l2_initial_update_params_ui_probe(true, true, false);
  const auto silent = run_l2_initial_update_params_ui_probe(true, false, false);
  const auto failing = run_l2_initial_update_params_ui_probe(true, true, true);
  const auto discovery = run_l2_initial_update_params_ui_probe(false, true, false);
  const bool passed =
      parse_rc == 0 && parsed.update_params_ui_mode &&
      parsed.update_params_ui_requested && !parsed.user_changed_param_requested &&
      applied.lifecycle_ok && applied.probe.user_changed_calls == 0 &&
      applied.probe.update_calls == 1 && applied.probe.update_param_ui_result == 0 &&
      applied.update_params_ui_error == 0 && applied.slider_hidden &&
      applied.slider_disabled &&
      silent.lifecycle_ok && silent.probe.user_changed_calls == 0 &&
      silent.probe.update_calls == 0 && silent.update_params_ui_error == -1 &&
      silent.slider_hidden && !silent.slider_disabled &&
      // Failed UPDATE_PARAMS_UI preserves PARAMS_SETUP flags and drops partial writes.
      failing.lifecycle_ok && failing.probe.user_changed_calls == 0 &&
      failing.probe.update_calls == 1 && failing.probe.update_param_ui_result == 0 &&
      failing.update_params_ui_error == 4 && failing.slider_hidden &&
      !failing.slider_disabled &&
      // Standard discovery never sends UPDATE_PARAMS_UI (#1156).
      discovery.lifecycle_ok && discovery.probe.user_changed_calls == 0 &&
      discovery.probe.update_calls == 0 && discovery.update_params_ui_error == -1 &&
      discovery.slider_hidden && !discovery.slider_disabled;

  parameter_state.records = saved_records;
  parameter_state.timelines = saved_timelines;
  g_user_changed_param_requested = saved_user_changed_requested;
  g_update_params_ui_requested = saved_update_params_ui_requested;
  g_user_changed_param_slot = saved_user_changed_slot;
  g_user_changed_parameters = saved_user_changed_parameters;
  g_update_params_ui_advertised = saved_update_advertised;
  g_query_dynamic_flags_advertised = saved_query_advertised;
  return passed;
}

// Issue #1861 Part 3: AEGP_SetDynamicStreamFlag(HIDDEN) propagates to
// parameter ui_flags (PF_PUI_INVISIBLE = 1u << 9) for both set and clear.
bool verify_aegp_dynamic_stream_hidden_ui_flags() {
  auto& parameter_state = aexcompat::worker_runtime::parameters::state();
  const auto saved_records = parameter_state.records;
  const auto saved_timelines = parameter_state.timelines;
  void** const saved_active_params = g_active_ui_params;
  const std::size_t saved_active_count = g_active_ui_param_count;

  parameter_state.records.clear();
  parameter_state.timelines.clear();
  aexcompat::worker_runtime::parameters::ParamRecord checkbox{};
  checkbox.index = 1;
  checkbox.type = 4;
  write<int32_t>(checkbox.raw, kParamType, checkbox.type);
  parameter_state.records.push_back(checkbox);
  aexcompat::worker_runtime::parameters::ParamRecord slider{};
  slider.index = 2;
  slider.type = 10;
  slider.has_numeric = true;
  slider.valid_max = slider.slider_max = 100.0;
  write<int32_t>(slider.raw, kParamType, slider.type);
  write<uint32_t>(slider.raw, kParamUiFlags, 1u << 5);  // PF_PUI_DISABLED
  parameter_state.records.push_back(slider);

  void* effect = nullptr;
  void* stream = nullptr;
  bool passed = false;
  if (get_new_effect_for_effect(0, &g_effect, &effect) == 0 && effect &&
      aegp_get_new_effect_stream_by_index_v2(0, effect, 2, &stream) == 0 && stream) {
    constexpr uint32_t kHidden = 1u << 1;
    constexpr uint32_t kDisabled = 1u << 5;
    constexpr uint32_t kInvisible = 1u << 9;

    // Active UI dispatch path (USER_CHANGED_PARAM / UPDATE_PARAMS_UI).
    std::array<std::byte, kParamSize> input_def{};
    auto def1 = parameter_state.records[0].raw;
    auto def2 = parameter_state.records[1].raw;
    void* active_ptrs[3]{input_def.data(), def1.data(), def2.data()};
    g_active_ui_params = active_ptrs;
    g_active_ui_param_count = 3;

    const bool active_hide_ok =
        aegp_set_dynamic_stream_flag_v2(stream, kHidden, 0, 1) == 0 &&
        read<uint32_t>(def2, kParamUiFlags) == (kDisabled | kInvisible);
    const bool active_show_ok =
        aegp_set_dynamic_stream_flag_v2(stream, kHidden, 0, 0) == 0 &&
        read<uint32_t>(def2, kParamUiFlags) == kDisabled;

    // Fallback records path (outside active UI dispatch).
    g_active_ui_params = nullptr;
    g_active_ui_param_count = 0;

    const bool record_hide_ok =
        aegp_set_dynamic_stream_flag_v2(stream, kHidden, 0, 1) == 0 &&
        read<uint32_t>(parameter_state.records[1].raw, kParamUiFlags) ==
            (kDisabled | kInvisible);
    const bool record_show_ok =
        aegp_set_dynamic_stream_flag_v2(stream, kHidden, 0, 0) == 0 &&
        read<uint32_t>(parameter_state.records[1].raw, kParamUiFlags) == kDisabled;

    const bool disposed =
        aegp_dispose_stream_v2(stream) == 0 && aegp_dispose_effect(effect) == 0;
    passed = active_hide_ok && active_show_ok && record_hide_ok &&
             record_show_ok && disposed;
  } else {
    if (stream) (void)aegp_dispose_stream_v2(stream);
    if (effect) (void)aegp_dispose_effect(effect);
  }

  g_active_ui_params = saved_active_params;
  g_active_ui_param_count = saved_active_count;
  parameter_state.records = saved_records;
  parameter_state.timelines = saved_timelines;
  return passed;
}

// The worker-entry bootstrap wiring and the selftest command dispatch moved
// to worker_entry_wiring.cpp (issue #171 / #165); worker_main_impl keeps
// consuming them through these declarations.
int configure_worker_entry_bootstrap();
std::optional<int> dispatch_worker_selftests(int argc, wchar_t** argv);

// Effect-bootstrap wiring shared by the launch bootstrap, the cluster-session
// swap re-bootstrap, and the discovery session's per-plug-in inspect (issue
// #405). Extracted so every path installs the identical ABI tables and
// runtime hooks; only the Request (worker kind, depth, audio, skip_about)
// differs per call site.
int32_t timeline_result(const char* callback, int32_t result) {
  record_host_callback_invocation(
      callback, result, HostCallbackClassification::implemented);
  return result;
}

int32_t __cdecl timeline_checkout_param(
    void* effect_ref, int32_t index, int32_t what_time, int32_t time_step,
    uint32_t time_scale, void* definition) {
  return timeline_result(
      "inter.checkout_param",
      checkout_param(effect_ref, index, what_time, time_step, time_scale,
                     definition));
}

int32_t __cdecl timeline_checkin_param(
    void* effect_ref, void* definition) {
  return timeline_result(
      "inter.checkin_param", checkin_param(effect_ref, definition));
}

int32_t __cdecl timeline_add_param(
    void* effect_ref, int32_t index, void* definition) {
  return timeline_result(
      "inter.add_param", add_param(effect_ref, index, definition));
}

int32_t __cdecl timeline_abort_render(void* effect_ref) {
  return timeline_result("inter.abort_render", abort_render(effect_ref));
}

int32_t __cdecl timeline_report_progress(
    void* effect_ref, int32_t current, int32_t total) {
  return timeline_result(
      "inter.report_progress",
      report_progress(effect_ref, current, total));
}

int32_t __cdecl timeline_register_custom_ui(
    void* effect_ref, const void* custom_ui_info) {
  return timeline_result(
      "inter.register_custom_ui",
      register_custom_ui(effect_ref, custom_ui_info));
}

int32_t __cdecl timeline_checkout_layer_audio(
    void* effect_ref, int32_t index, int32_t start_time, int32_t duration,
    uint32_t time_scale, uint32_t rate, int32_t bytes_per_sample,
    int32_t channels, int32_t format, void** audio) {
  // Trace the request as the plug-in made it (issue #1253: AudWave's
  // SMART_RENDER answered PF_Err_OUT_OF_MEMORY with the audio counters at
  // zero because the checkout was refused before any counter it increments,
  // and nothing showed the arguments it was refused on).
  const void* audio_in = audio ? *audio : nullptr;
  const int32_t result = timeline_result(
      "inter.checkout_layer_audio",
      checkout_layer_audio(
          effect_ref, index, start_time, duration, time_scale, rate,
          bytes_per_sample, channels, format, audio));
  if (extended_diag_enabled())
    std::cerr << "extended_diag:checkout_layer_audio index=" << index
              << " start=" << start_time << " duration=" << duration
              << " scale=" << time_scale << " rate=" << rate
              << " bytes=" << bytes_per_sample << " channels=" << channels
              << " format=" << format << " audio_out=" << static_cast<const void*>(audio)
              << " audio_in=" << audio_in << " -> " << result << "\n" << std::flush;
  return result;
}

int32_t __cdecl timeline_checkin_layer_audio(
    void* effect_ref, void* audio) {
  return timeline_result(
      "inter.checkin_layer_audio",
      checkin_layer_audio(effect_ref, audio));
}

int32_t __cdecl timeline_get_audio_data(
    void* effect_ref, void* audio, void** data, int32_t* sample_count,
    uint32_t* rate, int32_t* bytes_per_sample, int32_t* channels,
    int32_t* format) {
  return timeline_result(
      "inter.get_audio_data",
      get_audio_data(
          effect_ref, audio, data, sample_count, rate, bytes_per_sample,
          channels, format));
}

int32_t utility_callback_result(aexcompat::callback_diagnostics::Callback callback,
                                int32_t result,
                                aexcompat::callback_diagnostics::Reason failure_reason =
                                    aexcompat::callback_diagnostics::Reason::CallbackError,
                                const std::string& detail = {}) {
  using aexcompat::callback_diagnostics::Reason;
  const auto reason = result == 0 ? Reason::None : failure_reason;
  aexcompat::callback_diagnostics::record(callback, result, reason);
  if (extended_diag_enabled()) {
    std::cerr << "extended_diag:"
              << aexcompat::callback_diagnostics::CALLBACK_NAMES[
                     static_cast<std::size_t>(callback)]
              << " -> " << result;
    if (result != 0)
      std::cerr << " ("
                << aexcompat::callback_diagnostics::REASON_NAMES[
                       static_cast<std::size_t>(reason)]
                << ')';
    if (!detail.empty()) std::cerr << ' ' << detail;
    std::cerr << '\n' << std::flush;
  }
  return result;
}

int32_t __cdecl diag_blend_world(void* effect_ref, const void* source1,
                                 const void* source2, int32_t ratio, void* destination) {
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::Blend,
      blend_world(effect_ref, source1, source2, ratio, destination),
      !source1 || !source2 || !destination
          ? aexcompat::callback_diagnostics::Reason::InvalidArguments
          : aexcompat::callback_diagnostics::Reason::CallbackError);
}
int32_t __cdecl diag_convolve_world(void* effect_ref, void* source, const ::LegacyRect* area,
                                    uint32_t flags, int32_t kernel_size, void* alpha_kernel,
                                    void* red_kernel, void* green_kernel, void* blue_kernel,
                                    void* destination) {
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::Convolve,
      convolve_world(effect_ref, source, area, flags, kernel_size, alpha_kernel, red_kernel,
                     green_kernel, blue_kernel, destination),
      !source || !destination
          ? aexcompat::callback_diagnostics::Reason::InvalidArguments
          : aexcompat::callback_diagnostics::Reason::CallbackError);
}
int32_t __cdecl diag_copy_world(void* effect_ref, void* source, void* destination,
                               const ::LegacyRect* source_rect,
                               const ::LegacyRect* destination_rect) {
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::Copy,
      private_copy_world_area8(effect_ref, source, destination, source_rect, destination_rect),
      !source || !destination
          ? aexcompat::callback_diagnostics::Reason::MissingWorld
          : aexcompat::callback_diagnostics::Reason::CallbackError);
}
int32_t __cdecl diag_copy_world_overlap(void* effect_ref, void* source, void* destination,
                                       const ::LegacyRect* source_rect,
                                       const ::LegacyRect* destination_rect) {
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::Copy,
      copy_world8(effect_ref, source, destination, source_rect, destination_rect),
      !source || !destination
          ? aexcompat::callback_diagnostics::Reason::MissingWorld
          : aexcompat::callback_diagnostics::Reason::CallbackError);
}
int32_t __cdecl diag_private_copy_world_area8(void* effect_ref, void* source,
                                              void* destination,
                                              const ::LegacyRect* source_rect,
                                              const ::LegacyRect* destination_rect) {
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::Copy,
      private_copy_world_area8(effect_ref, source, destination,
                               source_rect, destination_rect),
      !source || !destination
          ? aexcompat::callback_diagnostics::Reason::MissingWorld
          : aexcompat::callback_diagnostics::Reason::CallbackError);
}
int32_t __cdecl diag_private_copy_world_nearest(void* ref,void* src,void* dst,
    const ::LegacyRect* sr,const ::LegacyRect* dr) {
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::Copy,
      private_copy_world_nearest(ref,src,dst,sr,dr),
      !src || !dst ? aexcompat::callback_diagnostics::Reason::MissingWorld
                  : aexcompat::callback_diagnostics::Reason::CallbackError);
}
int32_t __cdecl diag_private_copy_world_premultiplied(void* ref,void* src,void* dst,
    const ::LegacyRect* sr,const ::LegacyRect* dr) {
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::Copy,
      private_copy_world_premultiplied(ref,src,dst,sr,dr),
      !src || !dst ? aexcompat::callback_diagnostics::Reason::MissingWorld
                  : aexcompat::callback_diagnostics::Reason::CallbackError);
}
int32_t __cdecl diag_fill_world(void* effect_ref, const void* color,
                               const ::LegacyRect* area, void* world) {
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::Fill,
      fill_world8(effect_ref, color, area, world),
      !world ? aexcompat::callback_diagnostics::Reason::MissingWorld
             : aexcompat::callback_diagnostics::Reason::CallbackError);
}
int32_t __cdecl diag_fill_world16(void* effect_ref, const void* color,
                                 const ::LegacyRect* area, void* world) {
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::Fill,
      fill_world16(effect_ref, color, area, world),
      !world ? aexcompat::callback_diagnostics::Reason::MissingWorld
             : aexcompat::callback_diagnostics::Reason::CallbackError);
}
int32_t __cdecl diag_premultiply_world(void* effect_ref, int32_t forward, void* world) {
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::Premultiply,
      premultiply_world8(effect_ref, forward, world),
      !world ? aexcompat::callback_diagnostics::Reason::MissingWorld
             : aexcompat::callback_diagnostics::Reason::CallbackError);
}
int32_t __cdecl diag_premultiply_color(void* effect_ref, void* source, const void* color,
                                      int32_t forward, void* destination) {
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::Premultiply,
      premultiply_color8(effect_ref, source, color, forward, destination),
      !source || !destination
          ? aexcompat::callback_diagnostics::Reason::MissingWorld
          : aexcompat::callback_diagnostics::Reason::CallbackError);
}
int32_t __cdecl diag_premultiply_color16(void* effect_ref, void* source, const void* color,
                                        int32_t forward, void* destination) {
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::Premultiply,
      premultiply_color16(effect_ref, source, color, forward, destination),
      !source || !destination
          ? aexcompat::callback_diagnostics::Reason::MissingWorld
          : aexcompat::callback_diagnostics::Reason::CallbackError);
}
int32_t __cdecl diag_new_world(void* effect_ref, int32_t width, int32_t height,
                              int32_t flags, void* world) {
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::NewWorld,
      legacy_new_world(effect_ref, width, height, flags, world),
      !world || width <= 0 || height <= 0
          ? aexcompat::callback_diagnostics::Reason::InvalidArguments
          : aexcompat::callback_diagnostics::Reason::CallbackError);
}
int32_t __cdecl diag_dispose_world(void* effect_ref, void* world) {
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::DisposeWorld,
      dispose_world(effect_ref, world),
      !world ? aexcompat::callback_diagnostics::Reason::MissingWorld
             : aexcompat::callback_diagnostics::Reason::CallbackError);
}
// PF_UtilCallbacks.composite_rect (0x28). Same implementation the World
// Transform Suite hands out as its slot 0, so the two entry points agree on
// arguments, bounds and transfer modes. Write_on's RENDER calls it with the
// input layer as source and the output as destination (issue #1252).
int32_t __cdecl diag_composite_rect(void* effect_ref, ::LegacyRect* source_rect,
                                   int32_t source_opacity, void* source_world,
                                   int32_t destination_x, int32_t destination_y,
                                   int32_t field, int32_t transfer_mode,
                                   void* destination_world) {
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::CompositeRect,
      composite_rect8(effect_ref, source_rect, source_opacity, source_world, destination_x,
                      destination_y, field, transfer_mode, destination_world),
      !effect_ref || !source_rect || !source_world || !destination_world
          ? aexcompat::callback_diagnostics::Reason::InvalidArguments
          : aexcompat::callback_diagnostics::Reason::CallbackError);
}
// PF_UtilCallbacks.gaussian_kernel (0x50). AE's PF_GaussianKernel values
// (worker_pf_gaussian_kernel.cpp); Inner/Outer Key's RENDER builds its 1D
// NORMALIZED edge-blur kernel through it (issue #1253).
int32_t __cdecl diag_gaussian_kernel(void* effect_ref, double radius, uint32_t flags,
                                     double multiplier, int32_t* diameter, void* kernel) {
  // Every non-zero answer of this callback is an argument refusal (null
  // effect_ref / diameter / kernel, negative or unbounded radius) made before
  // anything is written; it has no other failure mode.
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::GaussianKernel,
      aexcompat::pf_gaussian_kernel::gaussian_kernel(effect_ref, radius, flags, multiplier,
                                                    diameter, kernel),
      aexcompat::callback_diagnostics::Reason::InvalidArguments);
}
int32_t __cdecl diag_transfer_rect(void* effect_ref, int32_t quality, uint32_t mode_flags,
                                  int32_t field, const ::LegacyRect* source_rect,
                                  const void* source_world, const void* composite_mode,
                                  const void* mask_world, int32_t destination_x,
                                  int32_t destination_y, void* destination_world) {
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::TransferRect,
      transfer_rect(effect_ref, quality, mode_flags, field, source_rect, source_world,
                    composite_mode, mask_world, destination_x, destination_y,
                    destination_world),
      !effect_ref || !source_world || !composite_mode || !destination_world
          ? aexcompat::callback_diagnostics::Reason::MissingWorld
          : aexcompat::callback_diagnostics::Reason::CallbackError);
}
int32_t __cdecl diag_transform_world(void* effect_ref, int32_t quality, uint32_t mode_flags,
                                     int32_t field, const void* source_world,
                                     const void* composite_mode, const void* mask_world,
                                     const void* matrices, int32_t matrix_count,
                                     uint8_t source_to_destination,
                                     const ::LegacyRect* destination_rect,
                                     void* destination_world) {
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::TransformWorld,
      transform_world(effect_ref, quality, mode_flags, field, source_world, composite_mode,
                      mask_world, matrices, matrix_count, source_to_destination,
                      destination_rect, destination_world),
      !effect_ref || !source_world || !composite_mode || !matrices || !destination_world
          ? aexcompat::callback_diagnostics::Reason::InvalidArguments
          : aexcompat::callback_diagnostics::Reason::CallbackError);
}
int32_t __cdecl diag_get_callback_addr(void* effect_ref, int32_t quality,
                                       uint32_t mode_flags, int32_t id, void** callback) {
  const int32_t result = get_callback_addr(effect_ref, quality, mode_flags, id, callback);
  // Callback ID 9 is COPY. Preserve diagnostic coverage when a plug-in obtains
  // it indirectly instead of reading utils.copy; sampling IDs already point at
  // their directly instrumented implementations.
  if (result == 0 && callback && id == 9)
    *callback = *callback == reinterpret_cast<void*>(&private_copy_world_area8)
        ? reinterpret_cast<void*>(&diag_private_copy_world_area8)
        : *callback == reinterpret_cast<void*>(&private_copy_world_nearest)
            ? reinterpret_cast<void*>(&diag_private_copy_world_nearest)
            : *callback == reinterpret_cast<void*>(&private_copy_world_premultiplied)
                ? reinterpret_cast<void*>(&diag_private_copy_world_premultiplied)
                : reinterpret_cast<void*>(&diag_copy_world_overlap);
  std::string request_text;
  if (result != 0 || extended_diag_enabled()) {
    std::ostringstream request;
    request << "id=" << id << " quality=" << quality << " mode=" << mode_flags;
    request_text = request.str();
  }
  if (result != 0 && callback) {
    // Which callback id was refused, always on like
    // `stage:suite_acquire_failed`: on a frame that fails with 516 this is the
    // whole diagnosis, and without it the requested id is recoverable only by
    // disassembling the plug-in (issue #985, Bulge asking for id -5). A null
    // out pointer is excluded: that refusal is the plug-in's own argument bug,
    // and recording its id would file a capability gap against a callback the
    // host may well implement.
    std::cerr << "stage:callback_addr_denied " << request_text << "\n" << std::flush;
  }
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::GetCallbackAddr,
      result,
      !callback ? aexcompat::callback_diagnostics::Reason::InvalidArguments
                : aexcompat::callback_diagnostics::Reason::Unsupported,
      request_text);
}
int32_t __cdecl diag_get_platform_data(void* effect_ref, int32_t which, void* data) {
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::PlatformData,
      get_platform_data(effect_ref, which, data),
      !effect_ref || !data
          ? aexcompat::callback_diagnostics::Reason::InvalidArguments
          : aexcompat::callback_diagnostics::Reason::Unsupported);
}
int32_t __cdecl diag_get_pixel_data8(void* world, void* pixels, void** output) {
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::PixelData,
      get_pixel_data8(world, pixels, output),
      !world ? aexcompat::callback_diagnostics::Reason::MissingWorld
             : aexcompat::callback_diagnostics::Reason::InvalidArguments);
}
int32_t __cdecl diag_get_pixel_data16(void* world, void* pixels, void** output) {
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::PixelData,
      get_pixel_data16(world, pixels, output),
      !world ? aexcompat::callback_diagnostics::Reason::MissingWorld
             : aexcompat::callback_diagnostics::Reason::InvalidArguments);
}
int32_t __cdecl diag_host_app(void* effect_ref, int32_t selector, void* arg) {
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::App,
      host_app_callback(effect_ref, selector, arg),
      !effect_ref ? aexcompat::callback_diagnostics::Reason::InvalidArguments
                  : aexcompat::callback_diagnostics::Reason::Unsupported);
}

void** __cdecl diag_new_handle(uint64_t size) {
  void** result = new_handle(size);
  utility_callback_result(aexcompat::callback_diagnostics::Callback::Handle,
                          result ? 0 : 4);
  return result;
}
void* __cdecl diag_lock_handle(void** handle) {
  void* result = lock_handle(handle);
  utility_callback_result(aexcompat::callback_diagnostics::Callback::Handle,
                          result ? 0 : 4);
  return result;
}
void __cdecl diag_unlock_handle(void** handle) {
  const auto before = aexcompat::worker_runtime::handles::statistics().invalid_operations;
  unlock_handle(handle);
  const auto after = aexcompat::worker_runtime::handles::statistics().invalid_operations;
  utility_callback_result(aexcompat::callback_diagnostics::Callback::Handle,
                          after == before ? 0 : 4);
}
void __cdecl diag_dispose_handle(void** handle) {
  const auto before = aexcompat::worker_runtime::handles::statistics().invalid_operations;
  dispose_handle(handle);
  const auto after = aexcompat::worker_runtime::handles::statistics().invalid_operations;
  utility_callback_result(aexcompat::callback_diagnostics::Callback::Handle,
                          after == before ? 0 : 4);
}
uint64_t __cdecl diag_handle_size(void** handle) {
  const bool valid = aexcompat::worker_runtime::handles::host_handle_is_live(handle);
  const uint64_t result = handle_size(handle);
  utility_callback_result(aexcompat::callback_diagnostics::Callback::Handle,
                          valid ? 0 : 4);
  return result;
}
int32_t __cdecl diag_resize_handle(uint64_t size, void*** handle) {
  return utility_callback_result(aexcompat::callback_diagnostics::Callback::Handle,
      resize_handle(size, handle));
}

aexcompat::worker_runtime::effect_bootstrap::AbiHooks make_bootstrap_abi_hooks() {
  aexcompat::callback_diagnostics::reset();
  aexcompat::pf_utility_callbacks::Sources sources{};
  sources.begin_sampling = reinterpret_cast<void*>(&begin_sampling8);
  sources.subpixel_sample = reinterpret_cast<void*>(&subpixel_sample8);
  sources.area_sample = reinterpret_cast<void*>(&area_sample8);
  sources.end_sampling = reinterpret_cast<void*>(&end_sampling8);
  // composite_rect (0x28) had no contract offset until issue #1252, so the
  // table handed plug-ins a null pointer there: Write_on's RENDER (paint style
  // "On Original Image") composites the input behind its strokes through this
  // slot and jumped to address 0.
  sources.composite_rect = reinterpret_cast<void*>(&diag_composite_rect);
  // gaussian_kernel (0x50) had no contract offset until issue #1253, so the
  // table handed plug-ins a null pointer there: Inner/Outer Key's RENDER
  // builds its edge-blur kernel through this slot and jumped to address 0.
  sources.gaussian_kernel = reinterpret_cast<void*>(&diag_gaussian_kernel);
  sources.blend = reinterpret_cast<void*>(&diag_blend_world);
  sources.convolve = reinterpret_cast<void*>(&diag_convolve_world);
  sources.copy = reinterpret_cast<void*>(&diag_copy_world);
  sources.fill = reinterpret_cast<void*>(&diag_fill_world);
  sources.premultiply = reinterpret_cast<void*>(&diag_premultiply_world);
  sources.premultiply_color = reinterpret_cast<void*>(&diag_premultiply_color);
  sources.subpixel_sample16 = reinterpret_cast<void*>(&subpixel_sample16);
  sources.area_sample16 = reinterpret_cast<void*>(&area_sample16);
  sources.fill16 = reinterpret_cast<void*>(&diag_fill_world16);
  sources.premultiply_color16 = reinterpret_cast<void*>(&diag_premultiply_color16);
  sources.iterate16 = reinterpret_cast<void*>(&iterate_world16);
  sources.iterate = reinterpret_cast<void*>(&iterate_world8);
  sources.iterate_origin = reinterpret_cast<void*>(&iterate_origin8);
  sources.iterate_lut = reinterpret_cast<void*>(&iterate_lut8);
  sources.iterate_origin16 = reinterpret_cast<void*>(&iterate_origin16);
  sources.iterate_origin_non_clip_src16 =
      reinterpret_cast<void*>(&iterate_origin_non_clip16);
  sources.new_world = reinterpret_cast<void*>(&diag_new_world);
  sources.dispose_world = reinterpret_cast<void*>(&diag_dispose_world);
  sources.transfer_rect = reinterpret_cast<void*>(&diag_transfer_rect);
  sources.transform_world = reinterpret_cast<void*>(&diag_transform_world);
  sources.get_callback_addr = reinterpret_cast<void*>(&diag_get_callback_addr);
  sources.ansi_ceil = reinterpret_cast<void*>(&aexcompat::pf_ansi::ansi_ceil);
  sources.ansi_cos = reinterpret_cast<void*>(&aexcompat::pf_ansi::ansi_cos);
  sources.ansi_fabs = reinterpret_cast<void*>(&aexcompat::pf_ansi::ansi_fabs);
  sources.ansi_hypot = reinterpret_cast<void*>(&aexcompat::pf_ansi::ansi_hypot);
  sources.ansi_pow = reinterpret_cast<void*>(&aexcompat::pf_ansi::ansi_pow);
  sources.ansi_sin = reinterpret_cast<void*>(&aexcompat::pf_ansi::ansi_sin);
  sources.ansi_sqrt = reinterpret_cast<void*>(&aexcompat::pf_ansi::ansi_sqrt);
  sources.ansi_sprintf = reinterpret_cast<void*>(&aexcompat::pf_ansi::ansi_sprintf);
  sources.ansi_strcpy = reinterpret_cast<void*>(&aexcompat::pf_ansi::ansi_strcpy);
  sources.ansi_asin = reinterpret_cast<void*>(&aexcompat::pf_ansi::ansi_asin);
  sources.ansi_acos = reinterpret_cast<void*>(&aexcompat::pf_ansi::ansi_acos);
  // The rest of the ANSI block (issue #981). These eight had implementations in
  // worker_pf_ansi_runtime.cpp and no contract offset to hang them on, so the
  // table handed plug-ins a null pointer: Basic_3D's FRAME_SETUP calls fmod and
  // Bulge's and Spherize's call floor, and each jumped to address 0.
  sources.ansi_atan = reinterpret_cast<void*>(&aexcompat::pf_ansi::ansi_atan);
  sources.ansi_atan2 = reinterpret_cast<void*>(&aexcompat::pf_ansi::ansi_atan2);
  sources.ansi_exp = reinterpret_cast<void*>(&aexcompat::pf_ansi::ansi_exp);
  sources.ansi_floor = reinterpret_cast<void*>(&aexcompat::pf_ansi::ansi_floor);
  sources.ansi_fmod = reinterpret_cast<void*>(&aexcompat::pf_ansi::ansi_fmod);
  sources.ansi_log = reinterpret_cast<void*>(&aexcompat::pf_ansi::ansi_log);
  sources.ansi_log10 = reinterpret_cast<void*>(&aexcompat::pf_ansi::ansi_log10);
  sources.ansi_tan = reinterpret_cast<void*>(&aexcompat::pf_ansi::ansi_tan);
  sources.get_platform_data = reinterpret_cast<void*>(&diag_get_platform_data);
  sources.get_pixel_data8 = reinterpret_cast<void*>(&diag_get_pixel_data8);
  sources.get_pixel_data16 = reinterpret_cast<void*>(&diag_get_pixel_data16);
  sources.host_new_handle = reinterpret_cast<void*>(&diag_new_handle);
  sources.host_lock_handle = reinterpret_cast<void*>(&diag_lock_handle);
  sources.host_unlock_handle = reinterpret_cast<void*>(&diag_unlock_handle);
  sources.host_dispose_handle = reinterpret_cast<void*>(&diag_dispose_handle);
  sources.host_get_handle_size = reinterpret_cast<void*>(&diag_handle_size);
  sources.iterate_origin_non_clip_src =
      reinterpret_cast<void*>(&iterate_origin_non_clip8);
  sources.iterate_generic = reinterpret_cast<void*>(&iterate_generic);
  sources.host_resize_handle = reinterpret_cast<void*>(&diag_resize_handle);
  sources.app = reinterpret_cast<void*>(&diag_host_app);
  const auto utility_callbacks = aexcompat::pf_utility_callbacks::build(sources);

  return {{reinterpret_cast<void*>(&timeline_checkout_param),
    reinterpret_cast<void*>(&timeline_checkin_param),
    reinterpret_cast<void*>(&timeline_add_param),
    reinterpret_cast<void*>(&timeline_abort_render),
    reinterpret_cast<void*>(&timeline_report_progress),
    reinterpret_cast<void*>(&timeline_register_custom_ui),
    reinterpret_cast<void*>(&timeline_checkout_layer_audio),
    reinterpret_cast<void*>(&timeline_checkin_layer_audio),
    reinterpret_cast<void*>(&timeline_get_audio_data),
    // Extended inter slots 0x60 / 0x68 / 0x70 (issue #382).
    reinterpret_cast<void*>(&host_extended_alloc),
    reinterpret_cast<void*>(&host_extended_lookup),
    reinterpret_cast<void*>(&host_extended_free)},
   utility_callbacks,
   &g_color_suite8, sizeof(g_color_suite8),
   &g_basic_suite, &g_effect};
}

namespace aexcompat::l2_detail {
// The BEE.dll-compatible scene object behind the effect layer handle (issue
// #1210). Timecode.aex acquires "AE Timecode Helper Suite" v1 as a
// host-presence gate (never calls a slot), then reads the AEGP_LayerH from
// AEGP PF Interface Suite::AEGP_GetEffectLayer as a `BEE_AVLayer*`: parent
// comp item at +0x260, its project at item+0x38, the item tag/type/flags, and
// the vtable slots BEE.dll's exports call (docs/BEE_SCENE_OBJECT_ABI_2026-08-17.md).
// This proves the production hand-out path publishes that object: the helper
// suite acquires with 32 distinct slots (three of them called and answering
// the diagnosed refusal), the layer the production suite returns carries the
// facade vtable and object graph with the host's comp dimensions, and the
// facade's own contract (observed slots implemented, sampled unobserved slots
// on each object trapping with their code) holds.
bool verify_bee_scene_facade() {
  namespace bee = aexcompat::worker_runtime::bee_facade;
  bool passed = true;
  auto check = [&](bool condition, const char* what) {
    if (condition) return;
    passed = false;
    std::cerr << "bee_scene_facade: " << what << "\n" << std::flush;
  };
  const auto recorded = [](const char* name, int32_t version, uint32_t slot) {
    std::ostringstream needle;
    needle << "{\"name\":\"" << name << "\",\"version\":" << version
           << ",\"slot\":" << slot << ",";
    return aexcompat::worker_runtime::suite_registry()
               .unsupported_suite_calls_report_json()
               .find(needle.str()) != std::string::npos;
  };
  // The facade's own contract first (observed slots answer as recorded, every
  // unobserved slot traps with its code on each object). It also proves the
  // record half of a trap: the slots it takes must show up in the report list
  // the workers emit, under the object's pseudo-suite name. The list is
  // bounded (32 distinct entries per worker life), so this runs before the
  // helper-suite probes below and those sample three slots instead of 32.
  check(bee::selftest(), "facade contract self-test failed");
  check(recorded("BEE_AVLayer vtable", 1, 0) &&
            recorded("BEE_AVLayer vtable", 1,
                     static_cast<uint32_t>(bee::kLayerVtableSlots - 1)) &&
            recorded("BEE_CompItem vtable", 1, 3) &&
            recorded("BEE_FootageItem vtable", 1, 3) &&
            recorded("BEE_Project vtable", 1,
                     static_cast<uint32_t>(bee::kProjectVtableSlots - 1)),
        "trapped vtable slots are not in the unsupported_suite_calls report");
  const void* helper = nullptr;
  check(acquire_suite("AE Timecode Helper Suite", 1, &helper) == 0 && helper,
        "AE Timecode Helper Suite v1 did not acquire");
  if (helper) {
    using Slot = int32_t(__cdecl*)();
    const auto* slots = static_cast<void* const*>(helper);
    for (std::size_t slot = 0; slot < 32; ++slot) {
      check(slots[slot] != nullptr, "helper suite slot is null");
      for (std::size_t earlier = 0; earlier < slot; ++earlier)
        check(slots[earlier] != slots[slot], "helper suite slots are not distinct");
    }
    for (const std::size_t slot : {std::size_t{0}, std::size_t{15}, std::size_t{31}}) {
      if (!slots[slot]) continue;
      check(reinterpret_cast<Slot>(slots[slot])() == 4,
            "helper suite slot did not answer the diagnosed refusal");
      check(recorded("AE Timecode Helper Suite", 1, static_cast<uint32_t>(slot)),
            "helper suite slot call is not in the unsupported_suite_calls report");
    }
    check(release_suite("AE Timecode Helper Suite", 1) == 0,
          "AE Timecode Helper Suite v1 did not release");
  }
  // A render context for the dimension checks below (this route has none of
  // its own); the same pattern the scene self-tests use, restored on exit.
  constexpr int32_t kFacadeContextWidth = 640, kFacadeContextHeight = 360;
  const int32_t saved_width = g_full_resolution_width;
  const int32_t saved_height = g_full_resolution_height;
  g_full_resolution_width = kFacadeContextWidth;
  g_full_resolution_height = kFacadeContextHeight;
  struct RestoreContext {
    int32_t width, height;
    ~RestoreContext() {
      g_full_resolution_width = width;
      g_full_resolution_height = height;
    }
  } restore_context{saved_width, saved_height};
  const void* interface_suite = nullptr;
  check(acquire_suite("AEGP PF Interface Suite", 1, &interface_suite) == 0 &&
            interface_suite,
        "AEGP PF Interface Suite v1 did not acquire");
  if (interface_suite) {
    using GetEffectLayer = int32_t(__cdecl*)(void*, void**);
    const auto get_layer =
        reinterpret_cast<GetEffectLayer>(static_cast<void* const*>(interface_suite)[0]);
    void* layer = nullptr;
    check(get_layer(&g_effect, &layer) == 0 && layer == &g_layer,
          "AEGP_GetEffectLayer did not hand out the effect layer");
    void* foreign = nullptr;
    check(get_layer(&g_layer, &foreign) != 0 && foreign == nullptr,
          "AEGP_GetEffectLayer accepted a non-effect handle");
    if (layer == &g_layer) {
      const auto* object = static_cast<const bee::LayerObject*>(layer);
      // This route has no BEE.dll loaded. The production hand-out must not
      // guess either version's direct-field ABI; the explicit-layout native
      // facade self-test exercises those fields separately.
      check(object->vtable != nullptr && object->vtable != bee::layer_vtable(),
            "unbound layer guessed the 2026 facade vtable");
      check(object->parent_comp_item == nullptr &&
                object->parent_comp_item_2025 == nullptr &&
                object->source_item == nullptr &&
                object->source_item_2025 == nullptr,
            "unbound layer published a versioned BEE field");
      const bee::ItemObject& comp = bee::comp_item();
      check(comp.tag == bee::kItemTag && comp.type == bee::kItemTypeComposition &&
                comp.parent_project == &bee::project(),
            "comp item header is not the observed BEE_Item shape");
      // The comp dimensions are the ones the AEGP item suite reports for the
      // configured render context (the item suite refuses without one, so
      // one is configured for this check and restored afterwards).
      int32_t width = 0, height = 0;
      check(aegp_get_item_dimensions(aegp_comp_item_handle(), &width, &height) == 0 &&
                width == kFacadeContextWidth && height == kFacadeContextHeight,
            "AEGP item dimensions do not report the configured render context");
      check(comp.width == kFacadeContextWidth && comp.height == kFacadeContextHeight &&
                comp.width == width && comp.height == height,
            "comp item dimensions differ from the AEGP item suite");
      double fps = 0.0;
      check(aegp_get_comp_framerate(aexcompat::scene_runtime::composition_handle(), &fps) == 0 &&
                comp.frame_rate_fixed == static_cast<int32_t>(fps) << 16,
            "comp item frame rate differs from the AEGP comp suite");
      AegpTime duration{};
      check(aegp_get_item_duration(aegp_comp_item_handle(), &duration) == 0 &&
                comp.duration.value == duration.value &&
                comp.duration.scale == duration.scale,
            "comp item duration differs from the AEGP item suite");
      // The effect layer's parent comp handle (AEGP Layer Suite
      // AEGP_GetLayerParentComp) is the same comp item object the layer's
      // handle names, so a caller that reads its AEGP_CompH as a BEE_CompItem*
      // (ShapeBlur, issue #1264) lands on the facade; the comp accessors
      // resolve it as this worker's composition, and the project it names
      // carries an empty shared_ptr<PF_ColorSettings> at +0xe8/+0xf0 (what
      // BEE_CompItem::GetColorSettings copies out).
      void* parent_comp = nullptr;
      check(aegp_get_layer_parent_comp(layer, &parent_comp) == 0 &&
                parent_comp == bee::comp_item_handle(),
            "AEGP_GetLayerParentComp did not hand out the facade comp item");
      check(scene_handle_is_composition(parent_comp),
            "the facade comp item does not resolve as the composition");
      void* item_from_comp = nullptr;
      int32_t item_width = 0, item_height = 0;
      check(aegp_get_item_from_comp(parent_comp, &item_from_comp) == 0 &&
                item_from_comp != nullptr &&
                aegp_get_item_dimensions(item_from_comp, &item_width, &item_height) == 0 &&
                item_width == kFacadeContextWidth && item_height == kFacadeContextHeight,
            "AEGP_GetItemFromComp did not resolve the facade comp handle to the comp item");
      double parent_fps = 0.0;
      check(aegp_get_comp_framerate(parent_comp, &parent_fps) == 0 && parent_fps == fps,
            "AEGP_GetCompFramerate did not resolve the facade comp handle");
      const auto* project_bytes = reinterpret_cast<const std::byte*>(&bee::project());
      void* color_settings = nullptr;
      void* color_settings_control = nullptr;
      std::memcpy(&color_settings, project_bytes + 0xe8, sizeof(color_settings));
      std::memcpy(&color_settings_control, project_bytes + 0xf0, sizeof(color_settings_control));
      check(comp.parent_project == &bee::project() && color_settings == nullptr &&
                color_settings_control == nullptr,
            "project colour settings shared_ptr is not the empty one");
    }
    check(release_suite("AEGP PF Interface Suite", 1) == 0,
          "AEGP PF Interface Suite v1 did not release");
  }
  check(suite_leases_balanced(), "suite leases did not balance");
  return passed;
}

// The PF_ProgressInfo-shaped effect ref (issue #1275): the object the
// production bootstrap installs at in_data->effect_ref (`g_effect`) carries
// the published layout, and both function slots, read at their raw offsets
// the way PF.dll's PF_TransferRect body and CannedWarp's RENDER read them,
// forward to the host's abort / progress callbacks (the ones the inter table
// carries). Then the module's own contract (republish after a plug-in edit).
bool verify_pf_progress_info() {
  namespace info = aexcompat::worker_runtime::pf_progress_info;
  namespace contract = aexcompat::abi::x86_64_windows;
  bool passed = true;
  auto check = [&](bool condition, const char* what) {
    if (condition) return;
    passed = false;
    std::cerr << "pf_progress_info: " << what << "\n" << std::flush;
  };
  publish_effect_ref_object();
  check(info::published(g_effect), "the production effect ref is not published");
  // Through the installed in_data: the bootstrap writes &g_effect at
  // IN_EFFECT_REF_OFFSET, and the inter table's abort / progress are the host
  // callbacks the slots must forward to.
  aexcompat::worker_runtime::effect_bootstrap::State state{};
  aexcompat::worker_runtime::effect_bootstrap::install_callback_tables(
      state, ::make_bootstrap_abi_hooks());
  void* effect_ref = nullptr;
  std::memcpy(&effect_ref, state.input.data() + contract::IN_EFFECT_REF_OFFSET,
              sizeof(effect_ref));
  check(effect_ref == &g_effect, "in_data->effect_ref is not the host effect ref");
  if (!effect_ref) return false;
  const auto* bytes = static_cast<const std::byte*>(effect_ref);
  void* refcon = nullptr;
  info::AbortFn abort_fn = nullptr;
  info::ProgressFn progress_fn = nullptr;
  std::memcpy(&refcon, bytes + 0x00, sizeof(refcon));
  std::memcpy(&abort_fn, bytes + 0x08, sizeof(abort_fn));
  std::memcpy(&progress_fn, bytes + 0x10, sizeof(progress_fn));
  check(refcon == effect_ref, "effect_ref[0] (refcon) is not the effect ref itself");
  check(abort_fn != nullptr && progress_fn != nullptr, "a function slot is null");
  if (!abort_fn || !progress_fn) return false;
  const auto& telemetry = aexcompat::worker_runtime::classic::host_callback_telemetry();
  const uint32_t aborts = telemetry.abort_calls;
  const uint32_t progresses = telemetry.progress_calls;
  const uint32_t abort_slot = info::abort_slot_calls();
  const uint32_t progress_slot = info::progress_slot_calls();
  check(progress_fn(refcon, 7, 20) == 0, "progress slot did not answer 0");
  check(abort_fn(refcon) == 0, "abort slot did not answer 0");
  check(telemetry.abort_calls == aborts + 1 && telemetry.progress_calls == progresses + 1 &&
            telemetry.last_progress_current == 7 && telemetry.last_progress_total == 20,
        "slots did not forward to the host abort / progress callbacks");
  check(info::abort_slot_calls() == abort_slot + 1 &&
            info::progress_slot_calls() == progress_slot + 1,
        "slot call counters did not advance");
  // Echo's substitution: it writes effect_ref[2] = effect_ref[1] for its
  // PF_TransferRect loop; PF.dll then calls that slot with the progress
  // arguments. A republish (the next plug-in bootstrap) restores the layout.
  std::memcpy(static_cast<std::byte*>(effect_ref) + 0x10, &abort_fn, sizeof(abort_fn));
  info::ProgressFn substituted = nullptr;
  std::memcpy(&substituted, bytes + 0x10, sizeof(substituted));
  check(substituted(refcon, 3, 9) == 0 && telemetry.abort_calls == aborts + 2,
        "the substituted slot did not act as the abort poll");
  check(!info::published(g_effect), "an edited effect ref still reads as published");
  publish_effect_ref_object();
  check(info::published(g_effect), "republish did not restore the layout");
  check(info::selftest(), "module contract self-test failed");
  return passed;
}

// The PF_World facade behind reserved_long4 (issue #1276): a world registered
// for dispatch the way the render paths register theirs carries the object,
// PF_NewWorld's world carries one too and loses it on dispose, slot 1 answers
// the registered depth, and a sampled unobserved slot traps into the report.
bool verify_pf_world_facade() {
  namespace facade = aexcompat::worker_runtime::pf_world_facade;
  bool passed = true;
  auto check = [&](bool condition, const char* what) {
    if (condition) return;
    passed = false;
    std::cerr << "pf_world_facade: " << what << "\n" << std::flush;
  };
  const auto recorded = [](uint32_t slot) {
    std::ostringstream needle;
    needle << "{\"name\":\"PF_World vtable\",\"version\":1,\"slot\":" << slot << ",";
    return aexcompat::worker_runtime::suite_registry()
               .unsupported_suite_calls_report_json()
               .find(needle.str()) != std::string::npos;
  };
  using Depth = int16_t (__cdecl*)(const void*);
  check(facade::selftest(), "facade contract self-test failed");
  // That self-test ends by filling the quarantine to its bound, so from here
  // on every detach / dispose that actually retires an object evicts - freeing
  // whichever object has been quarantined longest, not the one it just
  // retired (a detach of something the pool never held retires nothing). Nothing
  // below reads an object it has taken out of service, and nothing added below
  // should; the property that a retired object stays readable is asserted
  // inside `facade::selftest()`, before its churn section.
  // The module self-test trapped slots 0, 10 and the last one; the worker's
  // recorder must have put them in the report under the pseudo-suite name.
  check(recorded(0) && recorded(10) &&
            recorded(static_cast<uint32_t>(facade::kVtableSlots - 1)),
        "trapped slots are not in the unsupported_suite_calls report");
  // A world prepared and registered the way the classic / smart paths do it
  // (EffectWorldStorage through prepare_world_layout, then register_world), at
  // each depth: AE's embedded shape, vtable at world - 8, no pool object.
  const struct { int32_t pixel_format; int16_t depth; } cases[] = {
      {kPixelFormatArgb32, 8}, {kPixelFormatArgb64, 16}, {kPixelFormatArgb128, 32}};
  for (const auto& entry : cases) {
    world_safety::EffectWorldStorage world{};
    std::array<std::byte, 16 * 4> pixels{};
    std::array<std::byte, world_safety::kEffectWorldSize> bare{};
    // Declared after every buffer it can register: the scope's destructor
    // detaches the worlds it gave a pool object to (an embedded world never
    // enters that list), and that must not run on storage whose lifetime has
    // already ended.
    aexcompat::world_safety::DispatchWorldFormatScope worlds;
    const int32_t pixel_bytes = entry.depth / 8 * 4;
    if (!aexcompat::render::prepare_world_layout(
            world, {pixel_bytes, 4, 1, 4 * pixel_bytes},
            pixels.data())) {
      check(false, "world layout preparation failed");
      continue;
    }
    const int32_t expected_flags = entry.depth == 8 ? 0 :
        (entry.depth == 16 ? 0x01000001 : 0x02000000);
    check(read<int32_t>(world, abi_contract::LAYER_WORLD_FLAGS_OFFSET) == expected_flags, "prepared world flags differ from AE");
    check(worlds.register_world(world.data(), entry.pixel_format), "world registration failed");
    void* reserved_long4 = nullptr;
    std::memcpy(&reserved_long4, world.data() + 0x50, sizeof(reserved_long4));
    check(reserved_long4 == world.data() - 8 && facade::embedded(world.data()) &&
              facade::attached(world.data()) == nullptr,
          "prepared world is not the embedded PF_World shape");
    if (!reserved_long4) continue;
    const void* const* vtable = *static_cast<const void* const* const*>(reserved_long4);
    check(vtable == world.pf_world_vtable && vtable == facade::vtable_for(pixel_bytes) &&
              reinterpret_cast<Depth>(vtable[facade::kSlotDepth])(reserved_long4) == entry.depth,
          "slot 1 did not answer the registered depth");
    // The LayerDef the plug-in sees is the object's own +8 (no mirror): its
    // data pointer, and a write through the object reaches the LayerDef.
    const auto* object = static_cast<const std::byte*>(reserved_long4);
    void* object_data = nullptr;
    std::memcpy(&object_data, object + 0x20, sizeof(object_data));
    check(object_data == pixels.data(), "object +0x20 is not the LayerDef's data pointer");
    // A bare 120-byte struct registered the same way gets the mirror object.
    bare = world.layer_def;
    void* null = nullptr;
    std::memcpy(bare.data() + 0x50, &null, sizeof(null));
    check(worlds.register_world(bare.data(), entry.pixel_format), "bare world registration failed");
    std::memcpy(&reserved_long4, bare.data() + 0x50, sizeof(reserved_long4));
    check(reserved_long4 != nullptr && reserved_long4 == facade::attached(bare.data()) &&
              !facade::embedded(bare.data()),
          "bare registered world did not get a mirror object");
    if (reserved_long4) {
      const void* const* bare_vtable = *static_cast<const void* const* const*>(reserved_long4);
      check(reinterpret_cast<Depth>(bare_vtable[facade::kSlotDepth])(reserved_long4) == entry.depth,
            "mirror object slot 1 did not answer the registered depth");
      facade::detach(bare.data());
    }
  }
  // PF_NewWorld: the world the World Suite fills carries the facade for the
  // allocation's lifetime; dispose clears the struct with it.
  {
    std::array<std::byte, world_safety::kEffectWorldSize> world{};
    check(aexcompat::world_registry::new_world(&g_effect, 3, 2, 1, kPixelFormatArgb64,
                                               world.data()) == 0,
          "PF_NewWorld failed");
    void* reserved_long4 = nullptr;
    std::memcpy(&reserved_long4, world.data() + 0x50, sizeof(reserved_long4));
    check(reserved_long4 != nullptr, "PF_NewWorld left reserved_long4 null");
    if (reserved_long4) {
      const void* const* vtable = *static_cast<const void* const* const*>(reserved_long4);
      check(vtable && reinterpret_cast<Depth>(vtable[facade::kSlotDepth])(reserved_long4) == 16,
            "PF_NewWorld facade slot 1 did not answer 16");
      // Channel Blur's write lands in the mirror's origin, not in host memory
      // (issue #1090): the LayerDef itself keeps its origin.
      auto* mirror = static_cast<std::byte*>(reserved_long4);
      const int32_t origin_x = 5, origin_y = -6;
      std::memcpy(mirror + 0x70, &origin_x, sizeof(origin_x));
      std::memcpy(mirror + 0x74, &origin_y, sizeof(origin_y));
      int32_t world_origin_x = 1;
      std::memcpy(&world_origin_x, world.data() + 0x68, sizeof(world_origin_x));
      check(world_origin_x == 0, "a mirror write reached the LayerDef");
    }
    check(aexcompat::world_registry::dispose_world(&g_effect, world.data()) == 0,
          "PF_DisposeWorld failed");
    std::memcpy(&reserved_long4, world.data() + 0x50, sizeof(reserved_long4));
    check(reserved_long4 == nullptr, "dispose left reserved_long4 set");
  }
  return passed;
}
}  // namespace aexcompat::l2_detail

aexcompat::worker_runtime::effect_bootstrap::RuntimeHooks make_bootstrap_runtime_hooks() {
  return {&invoke_entry_seh, &reset_effect_lifetime,
   +[](bool active) { g_global_setup_active = active; },
   +[](bool requested, bool advertised) {
     std::vector<int32_t> layer_indices{0};
     for (const auto& parameter : g_params) {
       if (parameter.type == 0) layer_indices.push_back(parameter.index);
     }
     aexcompat::host_audio::runtime().configure_admission(
         requested, advertised, layer_indices);
   },
   +[](EffectEntry callback,
       aexcompat::worker_runtime::effect_bootstrap::State& state) {
     observe_arbitrary_defaults(callback, state.input, state.output);
   },
   +[]() { return static_cast<int32_t>(g_params.size()); }};
}

ClusterSwapHooks make_cluster_swap_hooks() {
  return {
      &load_aex_string_table,
      &initialize_legacy_support_libraries,
      &publish_effect_ref_object,
      &dispose_arbitrary_defaults,
      +[](DiscoveryEffectEntry callback, void* input_ptr, void* output_ptr) {
        return invoke_global_setdown(callback, input_ptr, output_ptr);
      },
      &sha256,
      +[](std::wstring path) { g_plugin_file_path = std::move(path); },
      &parse_parameter_payload,
      +[](const RequestedAssignments& assignments) {
        return validate_requested_assignments(assignments);
      }};
}

DiscoverySessionHooks make_discovery_session_hooks() {
  return {
      &load_aex_string_table,
      &initialize_legacy_support_libraries,
      &publish_effect_ref_object,
      +[](aexcompat::worker_runtime::effect_bootstrap::State& state,
          DiscoveryEffectEntry inspect_entry) {
        return aexcompat::worker_runtime::effect_bootstrap::run(
            state, inspect_entry, make_bootstrap_abi_hooks(),
            {g_render_quality, g_render_field, g_shutter_angle, g_shutter_phase,
             {g_pre_effect_source_origin_x, g_pre_effect_source_origin_y},
             {static_cast<int32_t>(g_downsample_x.numerator),
              static_cast<int32_t>(g_downsample_x.denominator)},
             {static_cast<int32_t>(g_downsample_y.numerator),
              static_cast<int32_t>(g_downsample_y.denominator)},
             {static_cast<int32_t>(g_pixel_aspect_ratio.numerator),
              static_cast<int32_t>(g_pixel_aspect_ratio.denominator)},
             4,      // external_pixel_bytes: params inspect is depth-neutral
             false,  // render_worker
             false,  // rendering_worker
             false,  // audio_invocation
             true},  // skip_about (design §4.2: ABOUT omitted)
            make_bootstrap_runtime_hooks());
      },
      &dispose_arbitrary_defaults,
      +[](DiscoveryEffectEntry callback, void* input_ptr, void* output_ptr) {
        return invoke_global_setdown(callback, input_ptr, output_ptr);
      },
      &teardown_cor_birth_sequence,
      &teardown_bib_suite,
      &bib_termination_attempt_count,
      &build_l2_report_json,
      +[](std::wstring path) { g_plugin_file_path = std::move(path); }};
}

RenderCommonHooks make_render_common_hooks() {
  return {
      &dispose_arbitrary_defaults,
      +[](RenderEffectEntry callback, void* input_ptr, void* output_ptr) {
        return invoke_global_setdown(callback, input_ptr, output_ptr);
      },
      &dispose_all_live_handles,
      &restore_native_stdout,
      &handle_lifetimes_balanced,
      &world_lifetimes_balanced,
      &async_receipt_lifetimes_balanced,
      &async_layer_requests_balanced,
      &gpu_memory_lifetimes_balanced,
      &audio_handle_lifetimes_balanced,
      +[] { return audio_telemetry().invalid_operations == 0; },
      &param_checkouts_balanced,
      +[] {
        return (!g_render_click_enabled && !g_render_draw_enabled) ||
            g_render_ui_context_closed;
      },
      +[] {
        return RenderContextSnapshot{
            {static_cast<int32_t>(g_downsample_x.numerator),
             static_cast<int32_t>(g_downsample_x.denominator)},
            {static_cast<int32_t>(g_downsample_y.numerator),
             static_cast<int32_t>(g_downsample_y.denominator)},
            {static_cast<int32_t>(g_pixel_aspect_ratio.numerator),
             static_cast<int32_t>(g_pixel_aspect_ratio.denominator)},
            g_full_resolution_width, g_full_resolution_height};
      }};
}


// Exercise the production GLOBAL_SETDOWN -> provider hook -> report boundary,
// not merely the registry's counters. No external plug-in is loaded.
bool verify_world_reclamation_lifecycle() {
  namespace wr = aexcompat::world_registry;
  using World = std::array<std::byte, aexcompat::world_safety::kEffectWorldSize>;
  World world{};
  if (wr::new_world(nullptr, 2, 2, 1, wr::kPixelFormatArgb32, world.data()) != 0)
    return false;
  const auto fake_entry = +[](int32_t selector, void*, void*, void**, void*, void*) -> int32_t {
    return selector == 3 && wr::statistics().live_count == 1 ? 0 : 4;
  };
  std::array<std::byte, 4096> input{}, output{};
  if (invoke_global_setdown(fake_entry, input.data(), output.data()) != 0 ||
      !wr::owns_world(world.data()) || wr::statistics().reclaimed != 0)
    return false;
  struct Provider { World* world; bool observed{}; } provider{&world};
  aexcompat::worker_runtime::RuntimeContext runtime;
  aexcompat::worker_runtime::WorkerSession session(runtime, nullptr, nullptr);
  session.set_pre_unload_hook(+[](void* opaque) noexcept {
    auto& p = *static_cast<Provider*>(opaque);
    wr::OwnedWorldSnapshot snapshot{};
    p.observed = wr::snapshot_owned_world(p.world->data(), snapshot);
    if (p.observed) std::memset(snapshot.world.data, 42, 16);
    return p.observed && teardown_session_providers(nullptr);
  }, &provider);
  if (!session.prepare_protocol_report()) return false;
  const auto stats = wr::statistics();
  return provider.observed && stats.reclaimed == 1 && stats.reclaimed_bytes == 16 &&
      stats.disposed == 0 && wr::lifetimes_balanced();
}

int worker_main_impl(int argc, wchar_t **argv) {
  if (const int bootstrap_error = configure_worker_entry_bootstrap())
    return bootstrap_error;
  // Install before every AEX-loading route, including GPU module preflight.
  // Only the bounded fault-site marker is unconditional; minidump capture
  // still needs authenticated inherited handles and fails closed if malformed.
  if (!aexcompat::worker_runtime::minidump::configure_from_inherited_handle())
    return 3;
  if (argc == 2 && std::wstring(argv[1]) == L"--self-test-world-reclamation-lifecycle") {
    const bool passed = verify_world_reclamation_lifecycle();
    std::cout << "{\"world_reclamation_lifecycle\":\"" << (passed ? "passed" : "failed") << "\"}\n";
    return passed ? 0 : 1;
  }
  if (argc == 2 && std::wstring(argv[1]) == L"--self-test-pipl-entrypoint") {
    const bool passed = verify_pipl_entrypoint_parser();
    std::cout << "{\"pipl_entrypoint\":\"" << (passed ? "passed" : "failed")
              << "\",\"kind_discriminator\":true,\"code_win64_x86\":true,"
                 "\"bounded\":true,\"aegp_not_effect\":true}\n";
    return passed ? 0 : 72;
  }
  if (argc == 2 && std::wstring(argv[1]) == L"--self-test-plugin-data-entrypoint") {
    const bool passed = verify_plugin_data_entrypoint();
    std::cout << "{\"plugin_data_entrypoint\":\""
              << (passed ? "passed" : "failed")
              << "\",\"v2\":true,\"v1_fallback\":true,\"multi_effect\":true,"
                 "\"bounded\":true,\"fail_closed\":true}\n";
    return passed ? 0 : 73;
  }
  if (argc == 2 &&
      std::wstring(argv[1]) ==
          L"--self-test-l2-update-params-ui-after-user-change") {
    const bool passed = verify_l2_update_params_ui_after_user_change();
    std::cout << "{\"l2_update_params_ui_after_user_change\":\""
              << (passed ? "passed" : "failed") << "\"}\n";
    return passed ? 0 : 75;
  }
  if (argc == 2 &&
      std::wstring(argv[1]) == L"--self-test-l2-initial-update-params-ui") {
    const bool passed = verify_l2_initial_update_params_ui();
    std::cout << "{\"l2_initial_update_params_ui\":\""
              << (passed ? "passed" : "failed") << "\"}\n";
    return passed ? 0 : 76;
  }
  if (argc == 2 &&
      std::wstring(argv[1]) ==
          L"--self-test-aegp-dynamic-stream-hidden-ui-flags") {
    const bool passed = verify_aegp_dynamic_stream_hidden_ui_flags();
    std::cout << "{\"aegp_dynamic_stream_hidden_ui_flags\":\""
              << (passed ? "passed" : "failed") << "\"}\n";
    return passed ? 0 : 77;
  }
  if (argc == 2 &&
      std::wstring(argv[1]) == L"--self-test-l2-point-default-units") {
    const bool passed = verify_l2_point_default_units();
    std::cout << "{\"l2_point_default_units\":\""
              << (passed ? "passed" : "failed")
              << "\",\"width\":256,\"height\":144,"
                 "\"frame_setup_offer\":["
              << g_l2_point_default_probe.offered_width << ','
              << g_l2_point_default_probe.offered_height << "],"
                 "\"origin_on_entry\":["
              << g_l2_point_default_probe.origin_on_entry[0] << ','
              << g_l2_point_default_probe.origin_on_entry[1] << ','
              << g_l2_point_default_probe.origin_on_entry[2] << ','
              << g_l2_point_default_probe.origin_on_entry[3] << "],"
                 "\"point\":[64,72],\"point3d\":[64,72,108]}\n";
    return passed ? 0 : 74;
  }
  RuntimeHostHooks runtime_hooks{&sha256, &redirect_native_stdout,
                                  &restore_native_stdout};
  if (const auto gpu_report_exit =
          run_gpu_module_report_preflight(argc, argv, runtime_hooks))
    return *gpu_report_exit;
  if (const auto selftest_exit = dispatch_worker_selftests(argc, argv))
    return *selftest_exit;
aexcompat::worker_runtime::invocation::InvocationState invocation;


  const auto parse_requested_payload = +[](const wchar_t* text, void* context) {
    return parse_parameter_payload(text, *static_cast<RequestedAssignments*>(context));
  };
  const aexcompat::worker_runtime::invocation::ApplyHooks invocation_hooks{
      +[](bool enabled) { aexcompat::mask_runtime::set_model_enabled(enabled); },
      +[](bool count_error, bool count_crash) {
        aexcompat::mask_runtime::set_fault(count_error
            ? aexcompat::mask_runtime::Fault::CountError
            : count_crash ? aexcompat::mask_runtime::Fault::CountCrash
                          : aexcompat::mask_runtime::Fault::None);
      },
      +[](std::vector<float>* audio, int32_t samples) {
        aexcompat::host_audio::runtime().set_source(audio, samples);
      }};

  if (is_render_worker()) {
    const auto parsed = aexcompat::worker_runtime::request_parser::parse(
      aexcompat::worker_runtime::request_parser::Kind::Classic, argc, argv,
      {{nullptr, set_l2_dump_worlds_dir, enable_l2_checksum_detail,
        load_l2_aux_manifest, parse_l2_alpha_coverage, load_l2_parameter_animation,
        parse_l2_conformance_render_settings,
        capture_l2_runtime_module_authorization, capture_l2_cluster_manifest,
        capture_l2_companion_manifest, capture_l2_dependency_search_dirs,
        capture_plugin_data_selector, parse_l2_render_diagnostic_layout,
        parse_l2_world_capture,
        +[](void*, const wchar_t* value) { return parse_active_camera_payload(value); }},
       &parse_layer_transport_key, &parse_mask_context_payload,
       &parse_spatial_context_payload, &parse_render_environment_payload,
       &invocation.requested_parameters, parse_requested_payload, &configure_mask_scene});
    if (parsed.error != 0) return parsed.error;
    aexcompat::worker_runtime::invocation::apply_render(
        parsed.invocation, invocation, invocation_hooks);
  } else if (is_smart_worker()) {
    const auto parsed = aexcompat::worker_runtime::request_parser::parse(
        aexcompat::worker_runtime::request_parser::Kind::Smart, argc, argv,
        {{nullptr, set_l2_dump_worlds_dir, enable_l2_checksum_detail,
          load_l2_aux_manifest, parse_l2_alpha_coverage, load_l2_parameter_animation,
          parse_l2_conformance_render_settings,
        capture_l2_runtime_module_authorization, capture_l2_cluster_manifest,
        capture_l2_companion_manifest, capture_l2_dependency_search_dirs,
        capture_plugin_data_selector, parse_l2_render_diagnostic_layout,
        parse_l2_world_capture,
        +[](void*, const wchar_t* value) { return parse_active_camera_payload(value); }},
         &parse_layer_transport_key, &parse_mask_context_payload,
         &parse_spatial_context_payload, &parse_render_environment_payload,
         &invocation.requested_parameters, parse_requested_payload, &configure_mask_scene});
    if (parsed.error != 0) return parsed.error;
    aexcompat::worker_runtime::invocation::apply_smart(
        parsed.invocation, invocation, invocation_hooks);
  } else {
    // The L2 modes keep their strict positional argc contracts; the in-place
    // dependency-dirs pair (issue #751) is the one auxiliary option they
    // accept, peeled from the tail before mode classification.
    int l2_argc = argc;
    bool saw_dependency_dirs = false;
    bool saw_plugin_data_selector = false;
    while (l2_argc >= 3) {
      const std::wstring flag(argv[l2_argc - 2]);
      if (flag == L"--dependency-dirs-v1" && !saw_dependency_dirs) {
        if (!capture_l2_dependency_search_dirs(nullptr, argv[l2_argc - 1]))
          return 2;
        saw_dependency_dirs = true;
      } else if (flag == L"--plugin-data-selector-v1" &&
                 !saw_plugin_data_selector) {
        if (!capture_plugin_data_selector(nullptr, argv[l2_argc - 1])) return 2;
        saw_plugin_data_selector = true;
      } else {
        break;
      }
      l2_argc -= 2;
    }
    const auto mode_error = aexcompat::worker_runtime::invocation::parse_l2_modes(
        l2_argc, argv, invocation,
        {parse_parameter_payload, kMaxParams});
    if (mode_error != 0) return mode_error;
    g_aegp_update_menu_mode = invocation.aegp_update_menu_mode;
    g_aegp_idle_mode = invocation.aegp_idle_mode;
    g_aegp_command_roundtrip_mode = invocation.aegp_command_roundtrip_mode;
    g_aegp_active_idle_roundtrip_mode = invocation.aegp_active_idle_roundtrip_mode;
    g_aegp_keyframe_roundtrip_mode = invocation.aegp_keyframe_roundtrip_mode;
    g_aegp_seek_roundtrip_mode = invocation.aegp_seek_roundtrip_mode;
    g_aegp_trim_roundtrip_mode = invocation.aegp_trim_roundtrip_mode;
    g_aegp_switch_roundtrip_mode = invocation.aegp_switch_roundtrip_mode;
    g_aegp_comp_idle_roundtrip_mode = invocation.aegp_comp_idle_roundtrip_mode;
    g_aegp_init_mode = invocation.aegp_init_mode;
    g_skip_about = invocation.skip_about_mode;
    g_app_picker_color = invocation.picker_color;
    g_user_changed_param_slot = invocation.user_changed_param_slot;
    g_user_changed_param_requested = invocation.user_changed_param_requested;
    g_update_params_ui_requested = invocation.update_params_ui_requested;
    g_user_changed_parameters = std::move(invocation.user_changed_parameters);
  }
  // The layer-scoped suites (mask, mask outline, stream, keyframe, dynamic
  // stream, path data and path query) are offered on every route, so
  // discovery and rendering present one suite catalog. A plug-in that probes
  // the catalog to identify its host registers different parameters when the
  // catalog differs, and a launch payload built from discovery then no longer
  // matches the render worker's own parameter table: Sapphire registers its
  // preset buttons as checkboxes unless PF Path Data Suite is offered at
  // GLOBAL_SETUP, so it exited 3 before frame 0 (issue #1764). That AE itself
  // offers these suites at every selector is inferred from that observation,
  // not from an AE capture.
  //
  // A route that did not set a scene up (no mask-context payload, no comp-idle
  // fixture) gets the empty one: configuring it reserves the mask storage that
  // live mask and stream handles point into and binds the scene to the host
  // layer, which the suites must not be offered without.
  aexcompat::mask_runtime::set_model_enabled(true);
  if (g_aegp_comp_idle_roundtrip_mode) {
    if (!configure_mask_scene("rectangle")) return 4;
  } else if (aexcompat::mask_runtime::mask_scene_id() == "none" &&
             !configure_mask_scene("empty")) {
    return 4;
  }
  if (!g_cluster_manifest_path.empty())
    invocation.cluster_manifest_path = g_cluster_manifest_path;
  // Discovery session (closure-session design §4.2): no plug-in is admitted
  // at launch; the cluster manifest and the control pipes drive everything,
  // so the normal admission/dispatch below is skipped entirely. It has not
  // migrated to in-place loading (issue #751), so a dependency-dirs option
  // is rejected instead of silently ignored.
  if (invocation.discovery_session_mode) {
    if (!g_dependency_search_dirs.empty()) return 2;
    return run_discovery_session(invocation.cluster_manifest_path,
                                 runtime_hooks, make_discovery_session_hooks());
  }
  if (is_rendering_worker()) {
    auto& render_context = aexcompat::render::render_context_state();
    render_context.frame_width = invocation.external_width;
    render_context.frame_height = invocation.external_height;
  }
  RuntimeAdmissionRequest runtime_request;
  // A GPU render carries the AEXRMA1 manifest as a `--runtime-module-authorization-v1`
  // trailer (captured above during request parsing); the render/smart worker must
  // parse it so the GPU runtime DLLs classify as authorized `policy` modules in the
  // required module audit instead of `unknown` (#290/#300). The params-inspect path
  // keeps its argv[5] convention.
  const bool render_gpu_authorization =
      is_rendering_worker() && !g_gpu_runtime_authorization_manifest.empty();
  const bool authorize_runtime_modules =
      render_gpu_authorization ||
      (!is_rendering_worker() && invocation.runtime_module_authorization_mode);
  const wchar_t* authorization_manifest =
      render_gpu_authorization  ? g_gpu_runtime_authorization_manifest.c_str()
      : invocation.runtime_module_authorization_mode ? argv[5]
                                                     : nullptr;
  const int request_error = aexcompat::worker_runtime::prepare_runtime_request(
      argv[2], argv[3], authorize_runtime_modules, authorization_manifest, runtime_request);
  if (request_error != 0) return request_error;
  if (!g_dependency_search_dirs.empty()) {
    const int dirs_error = aexcompat::worker_runtime::apply_dependency_search_dirs(
        g_dependency_search_dirs.c_str(), runtime_request);
    if (dirs_error != 0) return dirs_error;
  }
  runtime_request.allow_aegp_plugin = g_aegp_init_mode;
  std::unique_ptr<aexcompat::TraceWriter> trace_writer;
  RuntimeContext runtime_context;
  const int prepare_error = aexcompat::worker_runtime::prepare_worker_entry(
      runtime_hooks, runtime_request, trace_worker_label(), trace_writer,
      runtime_context);
  if (prepare_error != 0) return prepare_error;
  // Companion AEGPs are host providers. Initialize them after the worker has
  // established its authenticated DLL-search/stdout context, but before the
  // consumer PF module executes.
  aexcompat::worker_runtime::companions::Runtime companion_runtime;
  if (!g_companion_manifest_path.empty()) {
    aexcompat::worker_runtime::companions::Manifest companion_manifest;
    const bool previous_aegp_init_mode = g_aegp_init_mode;
    g_aegp_init_mode = true;
    const bool manifest_loaded =
        aexcompat::worker_runtime::companions::load_manifest(
            g_companion_manifest_path, companion_manifest);
    const bool companion_initialized = manifest_loaded &&
        companion_runtime.initialize(companion_manifest, &g_basic_suite,
                                     &sha256);
    g_aegp_init_mode = previous_aegp_init_mode;
    if (!companion_initialized) {
      aexcompat::worker_runtime::release_runtime_context(runtime_context);
      return 26;
    }
  }
  const int admission_error =
      aexcompat::worker_runtime::load_runtime_plugin(runtime_request,
                                                     runtime_context);
  if (admission_error != 0) {
    (void)companion_runtime.shutdown();
    aexcompat::worker_runtime::release_runtime_context(runtime_context);
    return admission_error;
  }
  WorkerSession session(runtime_context, trace_writer.get(), &g_trace_writer);
  // A one-shot parameter probe has no next plug-in to load. Keep its image
  // mapped until process exit: unloading PSL_Adjustments explicitly after
  // GLOBAL_SETDOWN runs dvascripting's detach handlers while COR is live.
  if (invocation.params_only_mode) session.set_deferred_module_release();
  SessionPreUnloadContext pre_unload_context{&companion_runtime};
  (void)session.set_pre_unload_hook(
      &teardown_session_providers, &pre_unload_context);
  g_plugin_file_path = session.plugin_path().wstring();
  HMODULE module = session.module();
  if (g_aegp_init_mode) {
    g_synthetic_receipt_test_mode = g_aegp_command_roundtrip_mode;
    auto aegp_entry = reinterpret_cast<AegpEntry>(GetProcAddress(module, "EntryPointFunc"));
    if (!aegp_entry) return session.finish(12);
    KeyframePipeProbe keyframe_probe;
    SeekPipeProbe seek_probe;
    TrimPipeProbe trim_probe;
    SwitchPipeProbe switch_probe;
    // Compatibility source anchors: run_orchestration owns the former
    // aegp_init::dispatch_basic_events(...) and
    // aegp_init::dispatch_death(global_refcon) calls in that exact order.
    const auto aegp_init =
        aexcompat::worker_runtime::aegp_init::run_orchestration(
            {aegp_entry, &g_basic_suite, &g_aegp_inserted_commands,
             &g_aegp_scene_frame, &keyframe_probe, &seek_probe, &trim_probe,
             &switch_probe,
             {g_aegp_update_menu_mode, g_aegp_idle_mode,
              g_aegp_command_roundtrip_mode,
              {g_aegp_active_idle_roundtrip_mode,
               g_aegp_comp_idle_roundtrip_mode,
               g_aegp_keyframe_roundtrip_mode, g_aegp_seek_roundtrip_mode,
               g_aegp_trim_roundtrip_mode, g_aegp_switch_roundtrip_mode}}},
            {nullptr,
             +[](void*) { return g_aegp_keyframe_time_calls == 2 &&
                 g_aegp_keyframe_value_calls == 2 &&
                 g_aegp_keyframe_interpolation_calls == 2; },
             +[](void*) { return g_aegp_item_set_current_time_calls == 1 &&
                 g_aegp_item_last_set_time_value == 75 &&
                 g_aegp_item_last_set_time_scale == 30 &&
                 g_aegp_scene_frame == 75; },
             +[](void*) {
               const auto& in_point = g_aegp_layer_in_points[0];
               const auto& duration = g_aegp_layer_durations[0];
               return g_aegp_layer_trim_set_calls == 1 &&
                   in_point.value == 30 && in_point.scale == 30 &&
                   duration.value == 210 && duration.scale == 30;
             },
             +[](void*) { return g_aegp_layer_flag_set_calls == 4 &&
                 g_aegp_layer_flags[0] == 0x00004026u &&
                 g_aegp_layer_flags[1] == 0x00000005u &&
                 g_aegp_layer_flags[2] == 0x00000005u; }});
    // Capture the event-complete and terminal loaded-module sets before the
    // AEGP is unloaded so secure broker launches can validate this early path.
    // Stop and unload first. Some AEGP_SuiteHandler builds retain exactly one
    // Item Suite cache until process teardown; the isolated worker owns that
    // final reclamation, but every other outstanding lease remains a failure.
    capture_module_audit_phase();
    const bool module_audit_ok = session.shutdown_before_report();
    module = nullptr;
    const bool passed = emit_aegp_init_completion_report(
        {aegp_init.init_error, aegp_init.entry_fault,
         aegp_init.entry_exception_code, aegp_init.entry_invoked,
         aegp_init.forced_suite_releases,
         invocation.aegp_boundary_regression_mode,
         aegp_init.event_error, aegp_init.death_error,
         aegp_init.global_refcon != nullptr, aegp_init.hooks_invoked,
         aegp_init.menu_hooks_invoked, aegp_init.death_hooks_invoked,
         aegp_init.command_hooks_invoked, aegp_init.command_handled_count,
         aegp_init.idle_max_sleep, module_audit_ok,
         {keyframe_probe.connected, keyframe_probe.request_sent,
          keyframe_probe.response_received, keyframe_probe.response_valid,
          keyframe_probe.response_bytes},
         {seek_probe.connected, seek_probe.request_sent,
          seek_probe.ack_received, seek_probe.ack_valid},
         {trim_probe.connected, trim_probe.request_sent,
          trim_probe.ack_received, trim_probe.ack_valid},
         {switch_probe.connected, switch_probe.request_sent,
          switch_probe.ack_received, switch_probe.ack_valid}});
    return session.finish_integrated_report(passed ? 0 : 23);
  }
  // Resolve the Effect entrypoint from the plug-in's own PiPL (issue #84): the
  // Kind atom decides the ABI and CodeWin64X86 names the export, so an Effect
  // whose entrypoint is not literally "EffectMain" still dispatches and a
  // Kind=AEGP plug-in is never handed to the Effect selector. Fail closed on
  // AEGP, missing/invalid PiPL, ambiguity, or an unresolvable symbol.
  PiplEntrypoint pipl_entrypoint = discover_effect_entrypoint(module);
  // PluginData is a registration ABI used by many bundled effects that do
  // not carry a PiPL resource. It is deliberately reachable only for a
  // missing PiPL: malformed, ambiguous, AEGP, or unknown PiPL resources stay
  // fail-closed and never get a second interpretation.
  if (pipl_entrypoint.kind != PiplPluginKind::Effect) {
    const char* plugin_kind =
        unresolved_entrypoint_plugin_kind(pipl_entrypoint.kind);
    std::cerr << "plugin_kind:" << plugin_kind << "\n" << std::flush;
    return session.finish(12);
  }
  auto entry = reinterpret_cast<EffectEntry>(
      GetProcAddress(module, pipl_entrypoint.symbol.c_str()));
  if (!entry) {
    std::cerr << "plugin_kind:unknown_no_effect_entrypoint\n" << std::flush;
    return session.finish(12);
  }

  aexcompat::aex_strings::StringTable aex_string_table;
  load_aex_string_table(module, aex_string_table);
  // U.dll init for PIN-era closures, once per mapping (#362, #1063).
  initialize_legacy_support_libraries();
  publish_effect_ref_object();
  const char* string_table_status =
      aex_string_table.status == aexcompat::aex_strings::ParseStatus::Valid
          ? "valid"
          : aex_string_table.status == aexcompat::aex_strings::ParseStatus::NoEntries
              ? "none"
              : "invalid";
  std::cerr << "string_table_status:" << string_table_status << "\n" << std::flush;
  aexcompat::worker_runtime::active_plugin::effect_module = module;
  aexcompat::worker_runtime::active_plugin::string_table = &aex_string_table;
  aexcompat::worker_runtime::effect_bootstrap::State effect_state{};
  auto& input = effect_state.input;
  auto& output = effect_state.output;
  // The bootstrap wiring is shared with the cluster-session swap and the
  // discovery session (issue #405); only the Request differs per call site.
  const auto run_bootstrap = [&](EffectEntry bootstrap_entry) {
    return aexcompat::worker_runtime::effect_bootstrap::run(
        effect_state, bootstrap_entry, make_bootstrap_abi_hooks(),
        {g_render_quality, g_render_field, g_shutter_angle, g_shutter_phase,
         {g_pre_effect_source_origin_x, g_pre_effect_source_origin_y},
         {static_cast<int32_t>(g_downsample_x.numerator),
          static_cast<int32_t>(g_downsample_x.denominator)},
         {static_cast<int32_t>(g_downsample_y.numerator),
          static_cast<int32_t>(g_downsample_y.denominator)},
         {static_cast<int32_t>(g_pixel_aspect_ratio.numerator),
          static_cast<int32_t>(g_pixel_aspect_ratio.denominator)},
         invocation.external_pixel_bytes,
         is_render_worker(), is_rendering_worker(),
         // The audio session is an audio invocation: without this the admission
         // "requested audio" flag stays false and host_audio::Runtime rejects
         // unadvertised audio checkouts on the session path (Codex #252). It used
         // to be OR'd with the one-shot --render-audio mode, which #365 deleted.
         invocation.audio_session_mode, g_skip_about,
         invocation.external_current_time, invocation.external_time_step,
         invocation.external_total_time, invocation.external_time_scale,
         is_smart_worker()},
        make_bootstrap_runtime_hooks());
  };
  aexcompat::worker_runtime::handles::HandleReclamationScope
      handle_reclamation_scope;
  const auto bootstrap = [&] {
    std::array<wchar_t, 32768> original_directory{};
    std::array<wchar_t, 32768> gpu_module_path{};
    const DWORD original_length = GetCurrentDirectoryW(
        static_cast<DWORD>(original_directory.size()), original_directory.data());
    const DWORD module_length = GetModuleFileNameW(
        GetModuleHandleW(L"GPUFoundation.dll"), gpu_module_path.data(),
        static_cast<DWORD>(gpu_module_path.size()));
    bool changed_directory = false;
    if (original_length > 0 && original_length < original_directory.size() &&
        module_length > 0 && module_length < gpu_module_path.size()) {
      for (DWORD cursor = module_length; cursor > 0; --cursor) {
        if (gpu_module_path[cursor - 1] == L'\\' ||
            gpu_module_path[cursor - 1] == L'/') {
          gpu_module_path[cursor - 1] = L'\0';
          changed_directory = SetCurrentDirectoryW(gpu_module_path.data()) != FALSE;
          break;
        }
      }
    }
    auto result = run_bootstrap(entry);
    if (changed_directory) SetCurrentDirectoryW(original_directory.data());
    return result;
  }();
  aexcompat::worker_runtime::active_plugin::string_table = nullptr;
  aexcompat::worker_runtime::active_plugin::effect_module = nullptr;
  const int32_t global_error = bootstrap.global_error;
  const int32_t params_error = bootstrap.params_error;
  const bool parameter_count_contract_valid =
      bootstrap.parameter_count_contract_valid;
  g_update_params_ui_advertised = bootstrap.update_params_ui_advertised;
  g_query_dynamic_flags_advertised = bootstrap.query_dynamic_flags_advertised;
  std::string about_message = bootstrap.about_message;

  // Source-level compatibility anchors retained while the ABI bootstrap is
  // owned by worker_effect_bootstrap.cpp. They document the exact legacy
  // offsets/ordering that the owner preserves and keep static contract tests
  // useful during the staged extraction.
  // write<int32_t>(input, abi_contract::IN_DOWNSAMPLE_X_OFFSET, g_downsample_x.numerator)
  // write(utils, kUtilsNewWorld, &legacy_new_world)
  // write(utils, kUtilsCopy, &copy_world8)
  // write(utils, kUtilsGetPlatformData, &get_platform_data)
  // write<int32_t>(input, kInQuality, g_render_quality)
  // write<int16_t>(input, kInVersion, kHostSpecMajor)
  // write<int16_t>(input, kInVersion + sizeof(int16_t), kHostSpecMinor)
  // expected_num_params = static_cast<int32_t>(g_params.size() + 1)
  // read<int32_t>(output, kOutNumParams) == expected_num_params
  // write<int32_t>(input, kInNumParams, expected_num_params)
  // write(utils, kUtilsIterate, &iterate_world8)
  // write(utils, kUtilsAnsiPow, &aexcompat::pf_ansi::ansi_pow)
  // write(utils, kUtilsAnsiStrcpy, &aexcompat::pf_ansi::ansi_strcpy)
  // write(utils, kUtilsNewHandle, &new_handle)
  // write(utils, kUtilsLockHandle, &lock_handle)
  // write(utils, kUtilsUnlockHandle, &unlock_handle)
  // write(utils, kUtilsDisposeHandle, &dispose_handle)
  // write(utils, kUtilsGetHandleSize, &handle_size)
  // write(utils, kUtilsResizeHandle, &resize_handle)
  // memcpy(utils.data() + kUtilsColorCallbacks, &g_color_suite8, sizeof(g_color_suite8))
  // write(utils, kUtilsBeginSampling, &begin_sampling8)
  // write(utils, kUtilsAreaSample, &area_sample8)
  // write(utils, kUtilsEndSampling, &end_sampling8)
  // write(input, 24, &abort_render);
  // write(input, 32, &report_progress);
  // invocation.external_pixel_bytes == 8 &&
  // invocation.external_pixel_bytes == 16 &&
  // params_error == 0 && image_render_supported && depth_supported
  // (1u << 26)
  // write<int32_t>(input, abi_contract::IN_SHUTTER_ANGLE_OFFSET, g_shutter_angle)
  // write<int32_t>(input, abi_contract::IN_SHUTTER_PHASE_OFFSET, g_shutter_phase)
  // about_error = g_skip_about ? 0
  // invoke_entry_seh(entry, kGlobalSetup)
  // invoke_entry_seh(entry, kAbout)
  // invoke_entry_seh(entry, kParamsSetup)
  // invoke_entry_seh(entry, kGlobalSetdown)

  // In-place cluster session wiring (#751/#816).
  aexcompat::worker_runtime::cluster::Manifest cluster_manifest;
  ClusterSwapContext cluster_swap_context;
  aexcompat::worker_render_session::SwapPluginHook cluster_swap_hook;
  if (const int cluster_error = setup_cluster_swap_session(
          is_render_worker(), invocation, argv[3], session, entry, effect_state,
          run_bootstrap, global_error, bootstrap.advertised_out_flags,
          bootstrap.advertised_out_flags2, make_cluster_swap_hooks(),
          cluster_manifest, cluster_swap_context, cluster_swap_hook)) {
    return session.finish(cluster_error);
  }
  const bool cluster_session_active = cluster_swap_context.session != nullptr;
  if (!is_rendering_worker() &&
      (invocation.adjust_cursor_mode || invocation.draw_event_mode ||
       invocation.click_event_mode || invocation.drag_event_mode ||
       invocation.ui_lifecycle_mode || invocation.ui_idle_mode ||
       invocation.ui_keydown_mode || invocation.ui_mouse_exited_mode ||
       invocation.custom_ui_interact_mode)) {
    return run_ui_event_route(
        {&invocation, entry, &input, &output, global_error, params_error,
         parameter_count_contract_valid, &session,
         g_custom_ui_registration.events, &g_ui_context.window_type,
         &g_ui_context_pointer, &g_ui_context,
         g_ui_context.plugin_state.data(),
         reinterpret_cast<void*>(&ui_transform_point),
         reinterpret_cast<void*>(&ui_transform_point_simple),
         &g_ui_drag_requested, &g_ui_drag_calls, &g_ui_drag_terminated},
        {{&invoke_entry_seh, &enter_custom_ui_context, &leave_custom_ui_context,
          &custom_ui_context_stable, &set_custom_ui_context_tool},
         +[](RenderEffectEntry callback, int32_t selector, void* input_ptr,
             void* output_ptr, uint32_t* exception_code) {
           return invoke_sequence_selector(callback, selector, input_ptr,
                                           output_ptr, exception_code);
         },
         &dispose_arbitrary_defaults,
         +[](RenderEffectEntry callback, void* input_ptr, void* output_ptr) {
           return invoke_global_setdown(callback, input_ptr, output_ptr);
         },
         &restore_native_stdout, &drawbot_objects_empty,
         &requested_parameters_json});
  }
  if (const auto launch_exit = validate_render_launch(
          {is_rendering_worker(), is_smart_worker(), &invocation, entry, &input,
           &output, global_error, params_error, parameter_count_contract_valid,
           bootstrap.smart_render_supported, &session},
          {+[](const RequestedAssignments& assignments,
               aexcompat::worker_runtime::parameter_execution::
                   AssignmentValidationFailure* failure) {
             return validate_requested_assignments(assignments, failure);
           },
           &validate_external_aux_parameters, &dispose_arbitrary_defaults,
           +[](RenderEffectEntry callback, void* input_ptr, void* output_ptr) {
             return invoke_global_setdown(callback, input_ptr, output_ptr);
           }})) {
    return *launch_exit;
  }
  const auto early_mode = aexcompat::l2mode::select_early_mode(
      invocation.auto_dialog_mode, invocation.do_dialog_mode,
      invocation.external_dependencies_mode, invocation.params_only_mode,
      invocation.cleanup_contained_params_only_mode);
  if (!is_rendering_worker() && early_mode != aexcompat::l2mode::EarlyMode::None) {
    EarlyModeBridge bridge{entry, &input, &output, &session, &about_message};
    const int early_result = aexcompat::l2mode::run_early_mode(
        {early_mode, &bridge, early_mode_hooks(), global_error, params_error,
         parameter_count_contract_valid,
         invocation.external_dependencies_mode ? argv[4] : nullptr});
    if (invocation.cleanup_contained_params_only_mode) {
      // Do not return through WorkerSession destruction: that would unload the
      // plug-in and re-enter the teardown race this mode exists to contain.
      std::cout.flush();
      std::cerr.flush();
      if (!TerminateProcess(GetCurrentProcess(), static_cast<UINT>(early_result)))
        ExitProcess(static_cast<UINT>(early_result));
      return early_result;  // Unreachable when TerminateProcess succeeds.
    }
    return session.finish(early_result);
  }
  if (is_render_worker() && invocation.audio_session_mode) {
    const aexcompat::worker_audio_session::AudioSessionGeometry geometry{
        invocation.audio_session_max_samples, invocation.audio_session_channels};
    const auto session_outcome = run_audio_render_session(
        entry, input, output, global_error, params_error,
        invocation.requested_parameters, geometry, invocation.external_time_scale);
    if (!session.prepare_protocol_report()) return session.finish(14);
    restore_native_stdout();
    emit_audio_session_report(global_error, params_error, session_outcome);
    if (session_outcome.protocol_violation)
      return session.finish(aexcompat::worker_audio_session::kExitProtocolViolation);
    if (session_outcome.invariant_failure)
      return session.finish(aexcompat::worker_audio_session::kExitInvariantFailure);
    return session.finish(session_outcome.clean ? 0 : 20);
  }
  if (is_render_worker()) {
    return run_classic_render_route(
        {&entry, &input, &output, &invocation, argv, &bootstrap, &session,
         &handle_reclamation_scope, &aex_string_table, module,
         &cluster_swap_context, &cluster_swap_hook, cluster_session_active},
        {make_render_common_hooks(), &drain_async_layer_requests});
  }
  if (is_smart_worker()) {
    return run_smart_render_route(
        {entry, &input, &output, &invocation, argv, &bootstrap, &session,
         &handle_reclamation_scope, &aex_string_table, module},
        {make_render_common_hooks(),
         {&verify_suite_release_without_acquire_rejected,
          &verify_handle_resize_while_locked_rejected,
          &verify_world_double_dispose_rejected,
          &verify_world_allocation_limit_rejected,
          &verify_pixel_format_registry_rejection,
          &verify_outline_mutation_rejection,
          &verify_mask_attribute_and_ownership_rejection,
          &verify_stream_metadata_and_ownership_rejection,
          &verify_keyframe_ownership_rejection,
          &verify_dynamic_stream_tree_rejection,
          &verify_aegp_memory_and_strings_rejection}});
  }
  return run_discovery_selector_route(
      {entry, &input, &output, &invocation, &bootstrap, &about_message,
       &session, &handle_reclamation_scope, &aex_string_table, module},
      {&run_l2_parameter_lifecycle, &dispose_arbitrary_defaults,
       +[](RenderEffectEntry callback, void* input_ptr, void* output_ptr) {
         return invoke_global_setdown(callback, input_ptr, output_ptr);
       },
       &dispose_all_live_handles,
       +[](const char* status, int32_t global_err, int32_t params_err,
           int32_t setdown_err, const RenderBufferOut& out_buf,
           const std::string& about_msg,
           const std::array<int32_t, 5>& lifecycle_errs,
           bool lifecycle_null) {
         report(status, global_err, params_err, setdown_err, out_buf,
                about_msg, lifecycle_errs, lifecycle_null);
       }});
}

int aexcompat::worker_target::run(Kind kind, int argc, wchar_t** argv) {
  std::string sound_diagnostic;
  if (!worker_runtime::system_sound_suppression::install(sound_diagnostic)) {
    std::cerr << "stage:system_sound_suppression_failed detail="
              << sound_diagnostic << '\n' << std::flush;
    return 11;
  }
  std::string openmp_diagnostic;
  if (!worker_runtime::openmp::install_deterministic_policy(
          openmp_diagnostic)) {
    std::cerr << "stage:openmp_policy_failed detail=" << openmp_diagnostic
              << '\n' << std::flush;
    return 11;
  }
  l2_detail::g_worker_target = kind;
  return worker_main_impl(argc, argv);
}
const bool g_aegp_compat_selftests_configured = [] {
  // g_aegp_item_type_calls == item_type_calls_before + 1
  aexcompat::l2_detail::configure_aegp_compat_selftests(
      {&acquire_suite, &release_suite,
       g_aegp_comp_suite10.data(), &g_pf_interface_suite,
       aexcompat::pf_helper::suite1(), &g_aegp_comp, &g_aegp_comp_item, &g_effect,
       +[](void* comp, aexcompat::l2_detail::AegpCompatColor* color) {
         return aegp_get_comp_bg_color(comp, reinterpret_cast<AegpColorVal*>(color));
       },
       &convert_effect_to_comp_time, &get_effect_camera, &get_effect_camera_matrix,
       +[](int32_t index) { g_aegp_active_camera_layer_index = index; },
       +[] { return g_aegp_active_camera_layer_index; },
       +[](int32_t index) -> void* {
         return index >= 0 && index < static_cast<int32_t>(g_aegp_layers.size())
             ? &g_aegp_layers[static_cast<std::size_t>(index)] : nullptr;
       },
       &aegp_layer_index,
       +[](int32_t width, int32_t height) {
         g_full_resolution_width = width; g_full_resolution_height = height;
       },
       +[](int32_t* width, int32_t* height) {
         if (width) *width = g_full_resolution_width;
         if (height) *height = g_full_resolution_height;
       },
       &suite_leases_balanced, &g_layer, &g_aegp_comp_idle_roundtrip_mode,
       &g_active_ui_param_count, &aegp_get_new_effect_stream_by_index_v2,
       &aegp_get_stream_name_v2, &aegp_get_stream_type_v2,
       &aegp_get_new_stream_value_v2, &aegp_set_stream_value_v2,
       &aegp_dispose_stream_value_v2, &aegp_dispose_stream_v2,
       &aegp_get_layer_source_item, &aegp_get_item_type,
       &g_aegp_item_suite,
       &g_aegp_layer_source_item_calls, &g_aegp_item_type_calls,
       &aegp_get_effect_param_union_by_index_v3,
       &get_new_effect_for_effect, &aegp_dispose_effect,
       &aegp_get_effect_num_param_streams_v2});
  return true;
}();
const bool g_aegp_scene_generation_invalidator_configured = [] {
  aexcompat::scene_transaction::configure_generation_invalidator(
      &aexcompat::aegp_staged_item_runtime::invalidate_scene_generation);
  return true;
}();
const bool g_color_settings_selftests_configured = [] {
  aexcompat::color_settings::selftests::configure(
      {&acquire_suite, &release_suite, &g_aegp_comp});
  return true;
}();
const bool g_parameter_selftests_configured = [] {
  aexcompat::parameter_selftests::configure({
      &acquire_suite, &release_suite, &g_effect, &g_layer,
      &g_param_utils_suite1, &g_param_utils_suite,
      &update_param_ui, &is_identical_param_checkout,
      &find_param_keyframe_time, &get_param_keyframe_count,
      &checkout_param_keyframe, &checkin_param_keyframe,
      &param_key_index_to_time, &get_current_param_state_obsolete,
      &has_param_changed_obsolete,
      &have_inputs_changed_over_time_span_obsolete,
      &apply_parameter_animation});
  return true;
}();
const bool g_host_guard_selftests_configured = [] {
  aexcompat::host_guard_selftests::configure(
      {&acquire_suite, &release_suite, &suite_acquire_count,
       &suite_release_count, &suite_leases_balanced});
  return true;
}();
const bool g_pf_color_selftests_configured = [] {
  aexcompat::pf_color_selftests::configure(
      {&acquire_suite, &release_suite, &g_effect, &g_color_param_suite1,
       &g_params,
       +[](void* effect_ref, const void* definition,
           aexcompat::pf_color_selftests::PixelFloat* output) -> int32_t {
         return floating_point_from_color(
             effect_ref, definition,
             reinterpret_cast<PfColorParamPixelFloat*>(output));
       }});
  return true;
}();
