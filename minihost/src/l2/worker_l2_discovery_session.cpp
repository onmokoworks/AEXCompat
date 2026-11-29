#include "worker_l2_discovery_session.hpp"

#include "native_stdout_guard.hpp"
#include "runtime_module_audit.hpp"
#include "strict_json.hpp"
#include "worker_active_plugin_context.hpp"
#include "worker_bee_scene_facade.hpp"
#include "worker_cluster_effect_state.hpp"
#include "worker_handle_runtime.hpp"
#include "worker_l2_entrypoint.hpp"
#include "worker_report.hpp"

#include <cstdio>
#include <iostream>
#include <sstream>
#include <utility>
#include <variant>

namespace aexcompat::l2_detail {
namespace {

// Loads a plug-in's embedded string table and publishes it as active. The
// launch path keeps its own local table; swapped/inspected plug-ins keep
// theirs in the session scope so the thread-local active pointer never
// dangles past the loader's frame.
void activate_plugin_string_table(
    HMODULE module, aex_strings::StringTable& table,
    bool (*load_table)(HMODULE, aex_strings::StringTable&)) {
  (void)load_table(module, table);
  const char* status =
      table.status == aex_strings::ParseStatus::Valid
          ? "valid"
          : table.status == aex_strings::ParseStatus::NoEntries
              ? "none"
              : "invalid";
  std::cerr << "string_table_status:" << status << "\n" << std::flush;
  worker_runtime::active_plugin::effect_module = module;
  worker_runtime::active_plugin::string_table = &table;
}

}  // namespace

worker_render_session::SwapPluginResult cluster_swap_invoke(
    void* opaque, int32_t plugin_index) {
  namespace cluster = worker_runtime::cluster;
  auto& context = *static_cast<ClusterSwapContext*>(opaque);
  worker_render_session::SwapPluginResult result;
  if (plugin_index < 0 ||
      plugin_index >= static_cast<int32_t>(context.manifest->plugins.size())) {
    result.hard_failure = true;
    return result;
  }
  const cluster::PluginEntry& plugin =
      context.manifest->plugins[static_cast<std::size_t>(plugin_index)];
  auto& input = context.effect_state->input;
  auto& output = context.effect_state->output;
  // GLOBAL_SETDOWN (design §4.1 step 1); dispose the arbitrary defaults first,
  // mirroring the teardown order of the close paths.
  if (*context.entry)
    context.hooks.dispose_arbitrary_defaults(*context.entry, input, output);
  if (context.current_global_error == 0 &&
      context.hooks.invoke_global_setdown(
          *context.entry, input.data(), output.data()) != 0) {
    result.hard_failure = true;
    return result;
  }
  // Steps 2-4: per-swap quiescence (the session-global BIB teardown hook is
  // NOT consumed here; it runs once at the terminal teardown), epoch
  // pre_unload, FreeLibrary of the plug-in only (the cookie and pinned
  // closure dependencies stay loaded).
  if (!context.session->swap_release_module(
          static_cast<uint32_t>(context.current_plugin_index))) {
    result.hard_failure = true;
    return result;
  }
  // The incoming plug-in's BEE facade activity is its own. A cluster session
  // hosts many plug-ins in one worker and the terminal report is written once
  // at process exit, so without a fresh window the block would describe every
  // plug-in the session ever held (issue #1264). Opened here, after the
  // outgoing plug-in is unloaded and before the incoming one is loaded: its
  // GLOBAL_SETUP / PARAMS_SETUP run in run_bootstrap below, and a plug-in that
  // asks for the effect layer there must count against itself. Should the
  // load below fail (exit 25), the terminal report's window covers only that
  // failed attempt; the outgoing plug-in's activity is not reported anywhere.
  worker_runtime::bee_facade::begin_attribution_window();
  // Step 5: authenticate plugins[N] against the manifest, then load with the
  // in-place admission flags. A failure means the real bytes changed under
  // the recorded identity (the #309 state transition) or the loader rejected
  // the closure. The broker's session-invalidation path reopens fresh
  // sessions and re-discovery converges on the new bytes, so the mismatch
  // stays a state transition rather than a launch gate.
  const std::filesystem::path path = cluster::plugin_path(
      *context.manifest, static_cast<std::size_t>(plugin_index));
  std::string actual_sha256;
  if (!context.hooks.sha256(path, actual_sha256) ||
      !cluster::hash_equals(actual_sha256, plugin.sha256)) {
    result.hard_failure = true;
    return result;
  }
  HMODULE module = LoadLibraryExW(
      path.c_str(), nullptr,
      LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32 |
          LOAD_LIBRARY_SEARCH_USER_DIRS);
  if (!module) {
    result.hard_failure = true;
    return result;
  }
  if (!context.session->swap_adopt_module(
          module, path, static_cast<uint32_t>(plugin_index))) {
    // The session rejected (and freed) the loaded module; no cleanup here.
    result.hard_failure = true;
    return result;
  }
  context.hooks.set_plugin_file_path(path.wstring());
  context.current_plugin_index = plugin_index;
  // Entrypoint resolution follows the launch rules (PiPL, then PluginData on a
  // missing PiPL only). A null entry in the swap result fails the session
  // closed like every other swap failure (the frame loop treats it as
  // swap_failure, exit 25): mid-session member changes reopen through the
  // broker's invalidation path rather than limping on a member-less session.
  PiplEntrypoint pipl_entrypoint = discover_effect_entrypoint(module);
  DiscoveryEffectEntry new_entry = nullptr;
  if (pipl_entrypoint.kind == PiplPluginKind::Effect)
    new_entry = reinterpret_cast<DiscoveryEffectEntry>(
        GetProcAddress(module, pipl_entrypoint.symbol.c_str()));
  *context.entry = new_entry;
  if (!new_entry) {
    context.current_global_error = -1;
    result.global_setup_error = -1;
    return result;
  }
  // The swapped-in plug-in's string table drives its PARAMS_SETUP lookups
  // (issue #396), replacing the launch plug-in's table.
  activate_plugin_string_table(module, context.aex_string_table,
                               context.hooks.load_aex_string_table);
  // Legacy support libraries in the closure (U.dll allocator for PIN-era
  // effects) get their init once per U.dll mapping, asked again for every
  // member so a first member without U.dll decides nothing (#362, #1063).
  context.hooks.initialize_legacy_support_libraries();
  context.hooks.publish_effect_ref_object();
  // GLOBAL_SETUP / PARAMS_SETUP through the launch bootstrap on fresh
  // buffers and fresh host records (ABOUT stays whatever the launch did).
  worker_runtime::cluster_effect_state::reset();
  *context.effect_state = worker_runtime::effect_bootstrap::State{};
  const auto bootstrap = context.run_bootstrap(new_entry);
  result.entry = new_entry;
  result.global_setup_error = bootstrap.global_error;
  result.params_setup_error = bootstrap.params_error;
  result.audio_effect_only = bootstrap.audio_effect_only;
  result.advertised_out_flags = bootstrap.advertised_out_flags;
  result.advertised_out_flags2 = bootstrap.advertised_out_flags2;
  context.current_global_error = bootstrap.global_error;
  // Step 6: the manifest payload (plugins[1..]) replaces the launch
  // assignments, riding the same argv encoding (design §2.2/§4.1).
  context.invocation->requested_parameters.clear();
  if (plugin.has_payload) {
    std::wstring widened;
    widened.reserve(plugin.payload.size());
    for (const unsigned char byte : plugin.payload)
      widened.push_back(static_cast<wchar_t>(byte));
    if (!context.hooks.parse_parameter_payload(
            widened.c_str(), context.invocation->requested_parameters) ||
        !context.hooks.validate_requested_assignments(
            context.invocation->requested_parameters)) {
      if (result.params_setup_error == 0) result.params_setup_error = -1;
    }
  }
  // A failed member never rendered; retain the last dispatchable member's
  // advertised flags alongside the last dispatched/captured pixel depth.
  if (result.global_setup_error == 0 && result.params_setup_error == 0) {
    context.current_advertised_out_flags = bootstrap.advertised_out_flags;
    context.current_advertised_out_flags2 = bootstrap.advertised_out_flags2;
  }
  return result;
}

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
    worker_render_session::SwapPluginHook& cluster_swap_hook) {
  namespace cluster = worker_runtime::cluster;
  if (!render_worker || !invocation.render_session_mode ||
      invocation.cluster_manifest_path.empty()) {
    return 0;
  }
  if (!cluster::load_manifest(invocation.cluster_manifest_path,
                              cluster_manifest))
    return 3;
  std::string argv_sha256;
  for (const wchar_t* character = launch_sha256_arg; *character; ++character) {
    if (*character > 0x7f) return 3;
    argv_sha256.push_back(static_cast<char>(*character));
  }
  if (!cluster::matches_launch_plugin(cluster_manifest, session.plugin_path(),
                                      argv_sha256))
    return 3;
  if (const int admit_error =
          cluster::admit_in_place_manifest_dirs(cluster_manifest))
    return admit_error;
  worker_runtime::configure_module_audit_cluster(cluster_manifest.module_bound,
                                                 {});
  worker_runtime::configure_module_audit_search_roots(
      cluster::in_place_audit_roots(cluster_manifest));
  session.set_deferred_module_release();
  cluster_swap_context.session = &session;
  cluster_swap_context.entry = &entry;
  cluster_swap_context.effect_state = &effect_state;
  cluster_swap_context.invocation = &invocation;
  cluster_swap_context.manifest = &cluster_manifest;
  cluster_swap_context.run_bootstrap = run_bootstrap;
  cluster_swap_context.hooks = hooks;
  cluster_swap_context.current_plugin_index = 0;
  cluster_swap_context.current_global_error = global_error;
  cluster_swap_context.current_advertised_out_flags = advertised_out_flags;
  cluster_swap_context.current_advertised_out_flags2 = advertised_out_flags2;
  cluster_swap_hook.context = &cluster_swap_context;
  cluster_swap_hook.invoke = &cluster_swap_invoke;
  cluster_swap_hook.plugin_count =
      static_cast<int32_t>(cluster_manifest.plugins.size());
  return 0;
}

int run_discovery_session(
    const std::wstring& manifest_argument,
    const worker_runtime::RuntimeHostHooks& runtime_hooks,
    const DiscoverySessionHooks& hooks) {
  namespace cluster = worker_runtime::cluster;
  namespace wr = worker_runtime;
  namespace wrs = worker_render_session;
  using strict_json::JsonValue;
  using strict_json::StrictJsonParser;
  using strict_json::json_exact_keys;
  using strict_json::json_i32;
  using strict_json::json_string;
  // Exit codes on this path: 2 usage, 3 manifest/config rejection, 11 DLL
  // policy/pin failure, 13 stdout redirect failure, 14 terminal audit
  // failure, 23 protocol violation, 25 swap/BIB-teardown failure (closure
  // design §7).
  if (manifest_argument.empty()) return 2;
  cluster::Manifest manifest;
  if (!cluster::load_manifest(manifest_argument, manifest)) return 3;
  wrs::SessionPipes pipes;
  if (!pipes.open_from_environment()) return 23;
  pipes.set_max_write_bytes(wrs::kMaxInspectReportBytes);
  if (!SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 |
                                LOAD_LIBRARY_SEARCH_USER_DIRS))
    return 11;
  if (const int admit_error = cluster::admit_in_place_manifest_dirs(manifest))
    return admit_error;
  wr::configure_module_audit_search_roots(
      cluster::in_place_audit_roots(manifest));
  wr::configure_module_audit_cluster(manifest.module_bound, {});
  wr::ModuleAuditReport& audit = wr::module_audit_report();
  audit.required = false;
  audit.recorded = true;
  audit.plugin_path = cluster::plugin_path(manifest, 0);
  if (!runtime_hooks.redirect_native_stdout()) {
    return 13;
  }

  // Match one-shot discovery and render sessions: disposal invalidates the
  // handle immediately, but its backing stays quarantined until all plug-in
  // teardown has returned. Keep the scope across member swaps/re-inspects so
  // stale handle identities cannot alias a later member's allocation.
  wr::handles::HandleReclamationScope handle_reclamation_scope;
  wr::effect_bootstrap::State effect_state;
  aex_strings::StringTable aex_string_table;
  HMODULE current_module = nullptr;
  DiscoveryEffectEntry current_entry = nullptr;
  PiplPluginKind current_entrypoint_kind = PiplPluginKind::Unknown;
  int32_t current_index = -1;
  std::string current_plugin_data_selector;
  int32_t current_global_error = -1;
  // GLOBAL_SETUP/GLOBAL_SETDOWN pairing state: the inspect column below ends
  // every successful setup with its setdown (the one-shot params-only column
  // the report must match), so a later swap, re-inspect, or teardown must not
  // set the plug-in down a second time — a duplicate GLOBAL_SETDOWN is a host
  // protocol violation plug-ins legitimately fail (real-env exit 25).
  bool current_setdown_pending = false;
  int32_t expected_request_index = 0;
  bool protocol_violation = false;
  bool swap_failure = false;
  bool bib_teardown_failed = false;
  bool cor_teardown_failed = false;
  // Whether the session's baseline post_load snapshot was taken (the first
  // successful load). An in-place load failure retires the previous plug-in
  // without loading a successor, so without this latch the next successful
  // load would overwrite the baseline with a later point in time.
  bool session_post_load_recorded = false;

  // Terminal teardown shared by every exit path after the session loop. The
  // ownership order is explicit (owner review P1-1, amended by issue #474's
  // deferred release): GLOBAL_SETDOWN -> plug-in/module audit -> PF/COR Death
  // (when COR Birth succeeded) -> BIB owned-only Terminate. The latter two
  // are session-global, run exactly once here — never per swap — and
  // never for a borrowed, missing, or init-failed BIB). No plug-in image or
  // pin is freed mid-process: everything unloads in one loader-ordered pass
  // at process exit. Cookie removal, stdout restore, final report follow.
  const auto finish_session = [&](int exit_code) -> int {
    if (current_module) {
      if (current_entry) {
        hooks.dispose_arbitrary_defaults(current_entry, effect_state.input,
                                         effect_state.output);
        if (current_setdown_pending) {
          hooks.invoke_global_setdown(current_entry, effect_state.input.data(),
                                      effect_state.output.data());
          current_setdown_pending = false;
        }
      }
      audit.pre_unload = wr::capture_module_audit();
      current_module = nullptr;
    }
    // A previous member may have birthed COR even if no current plug-in
    // survived. Retired images remain mapped until process exit (#474).
    if (!hooks.teardown_cor_birth_sequence()) cor_teardown_failed = true;
    if (!cor_teardown_failed && !hooks.teardown_bib_suite(nullptr))
      bib_teardown_failed = true;
    handle_reclamation_scope.reclaim();
    // The sealed-directory cookie stays too: a detaching DLL may delay-load
    // from the sealed root during process teardown.
    runtime_hooks.restore_native_stdout();
    const bool audit_ok = !audit.required ||
        (audit.pre_unload.status == "passed" && wr::module_audit_passed());
    std::ostringstream report;
    report << "{\"schema_version\":1,\"stage\":\"discovery_session\",\"status\":\""
           << (exit_code == 0 && !bib_teardown_failed && !cor_teardown_failed
                   ? "discovery_session_completed" : "discovery_session_failed")
           << "\",\"bib_terminations\":" << hooks.bib_termination_attempt_count()
           << ",\"module_audit\":" << wr::module_audit_json() << "}\n";
    if (!wr::emit_protocol_stdout(report.str())) return 23;
    if (!audit_ok && exit_code == 0) return 14;
    if ((bib_teardown_failed || cor_teardown_failed) && exit_code == 0)
      return 25;
    if (exit_code != 0) return exit_code;
    // The final report proves GLOBAL_SETDOWN, COR/BIB teardown, and terminal
    // module audit have completed. Returning through process-wide DLL/CRT
    // detach can block indefinitely when two otherwise healthy AEX have
    // shared a discovery worker (#419). Render sessions already use this
    // post-report process exit; do not skip any host teardown or turn a
    // failed terminal check into success.
    std::cout.flush();
    std::cerr.flush();
    std::fflush(stdout);
    std::fflush(stderr);
    if (!std::cout.good()) __fastfail(FAST_FAIL_FATAL_APP_EXIT);
    if (!TerminateProcess(GetCurrentProcess(), 0))
      __fastfail(FAST_FAIL_FATAL_APP_EXIT);
    __assume(0);
  };

  for (;;) {
    std::string message;
    const auto read_result = pipes.read_message(message);
    if (read_result == wrs::SessionPipes::ReadResult::Eof) break;
    if (read_result != wrs::SessionPipes::ReadResult::Message) {
      protocol_violation = true;
      break;
    }
    JsonValue root;
    if (!StrictJsonParser(std::move(message)).parse(root) ||
        !std::holds_alternative<JsonValue::Object>(root.value)) {
      protocol_violation = true;
      break;
    }
    const auto& object = std::get<JsonValue::Object>(root.value);
    std::string type;
    int32_t version{};
    if (!json_string(object, "type", type) || !json_i32(object, "v", version) ||
        version != 1) {
      protocol_violation = true;
      break;
    }
    if (type == "close") {
      if (!json_exact_keys(object, {"v", "type"})) protocol_violation = true;
      break;
    }
    int32_t plugin_index{};
    int32_t request_index{};
    int32_t effect_index{};
    std::string effect_match_name_hex;
    const bool has_effect_index = object.find("effect_index") != object.end();
    const bool has_effect_match =
        object.find("effect_match_name_hex") != object.end();
    if (type != "inspect_plugin" ||
        !(json_exact_keys(object,
                          {"v", "type", "plugin_index", "request_index"}) ||
          json_exact_keys(object,
                          {"v", "type", "plugin_index", "request_index",
                           "effect_index", "effect_match_name_hex"})) ||
        !json_i32(object, "plugin_index", plugin_index) ||
        !json_i32(object, "request_index", request_index) ||
        has_effect_index != has_effect_match ||
        (has_effect_index &&
         (!json_i32(object, "effect_index", effect_index) ||
          !json_string(object, "effect_match_name_hex",
                       effect_match_name_hex))) ||
        plugin_index < 0 ||
        plugin_index >= static_cast<int32_t>(manifest.plugins.size()) ||
        request_index != expected_request_index) {
      protocol_violation = true;
      break;
    }
    ++expected_request_index;
    std::string requested_plugin_data_selector;
    reset_plugin_data_selector();
    if (has_effect_index) {
      requested_plugin_data_selector = "v1|" + std::to_string(effect_index) +
          "|" + effect_match_name_hex;
      const std::wstring encoded(requested_plugin_data_selector.begin(),
                                 requested_plugin_data_selector.end());
      if (!capture_plugin_data_selector(nullptr, encoded.c_str())) {
        protocol_violation = true;
        break;
      }
    }

    std::string report_json;
    std::string error_kind;
    // Authenticates plugins[N] against the manifest and loads it with the
    // admission flags; null on failure. On the sealed path the caller fails
    // the session closed; on the in-place path (issue #751) the failure is
    // plug-in-local — `load_error_kind` names it (`identity_changed` when the
    // bytes no longer match the manifest, the #309 state transition;
    // `load_failed` when the loader rejected them) and the session continues.
    std::string load_error_kind;
    const auto load_manifest_plugin = [&](int32_t index) -> HMODULE {
      load_error_kind.clear();
      const std::filesystem::path path =
          cluster::plugin_path(manifest, static_cast<std::size_t>(index));
      std::string actual_sha256;
      if (!runtime_hooks.hash_file(path, actual_sha256)) {
        // The bytes could not be read at all (a sharing violation, a vanished
        // file): distinct from bytes that read but no longer match, so the
        // record does not claim an identity change it never observed.
        load_error_kind = "hash_unavailable";
        return nullptr;
      }
      if (!cluster::hash_equals(
              actual_sha256,
              manifest.plugins[static_cast<std::size_t>(index)].sha256)) {
        load_error_kind = "identity_changed";
        return nullptr;
      }
      HMODULE module = LoadLibraryExW(
          path.c_str(), nullptr,
          LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32 |
              LOAD_LIBRARY_SEARCH_USER_DIRS);
      if (!module) load_error_kind = "load_failed";
      return module;
    };
    // The inspect column, identical to the one-shot `--l2-params-only` path
    // (ABOUT omitted, GLOBAL_SETUP -> PARAMS_SETUP, dispose defaults,
    // GLOBAL_SETDOWN, then the L2 JSON minus module_audit).
    const auto inspect_column = [&] {
      wr::cluster_effect_state::reset();
      effect_state = wr::effect_bootstrap::State{};
      const auto bootstrap = hooks.run_inspect(effect_state, current_entry);
      current_global_error = bootstrap.global_error;
      current_setdown_pending = current_global_error == 0;
      const bool defaults_disposed = hooks.dispose_arbitrary_defaults(
          current_entry, effect_state.input, effect_state.output);
      const bool inspect_ready = current_global_error == 0 &&
          bootstrap.params_error == 0 &&
          bootstrap.parameter_count_contract_valid && defaults_disposed;
      bool checkpoint_written = true;
      // Keep the serialized checkpoint storage alive across GLOBAL_SETDOWN.
      // After a successful pipe write, the selector call below is the next
      // potentially faulting operation; string destruction cannot be mistaken
      // for a cleanup-selector crash.
      std::string checkpoint_report;
      std::string checkpoint;
      if (inspect_ready) {
        checkpoint_report = hooks.build_l2_report_json(
            "parameters_inspected_pre_setdown", current_global_error,
            bootstrap.params_error, -1, effect_state.output,
            bootstrap.about_message, {-1, -1, -1, -1, -1}, true,
            /*include_module_audit=*/false);
        while (!checkpoint_report.empty() &&
               (checkpoint_report.back() == '\n' ||
                checkpoint_report.back() == '\r'))
          checkpoint_report.pop_back();
        const std::string& plugin_sha256 =
            manifest.plugins[static_cast<std::size_t>(plugin_index)].sha256;
        checkpoint =
            "{\"v\":1,\"type\":\"inspect_checkpoint\",\"plugin_index\":" +
            std::to_string(plugin_index) + ",\"request_index\":" +
            std::to_string(request_index) + ",\"plugin_sha256\":\"" +
            plugin_sha256 + "\",\"report\":" + checkpoint_report + "}";
        checkpoint_written = !checkpoint_report.empty() &&
            pipes.write_message(checkpoint);
      }
      const int32_t setdown_error = current_setdown_pending
          ? hooks.invoke_global_setdown(current_entry,
                                        effect_state.input.data(),
                                        effect_state.output.data())
          : -1;
      current_setdown_pending = false;
      const bool ok = current_global_error == 0 &&
          bootstrap.params_error == 0 &&
          bootstrap.parameter_count_contract_valid && defaults_disposed &&
          setdown_error == 0;
      report_json = hooks.build_l2_report_json(
          ok ? "parameters_inspected" : "selector_error",
          current_global_error, bootstrap.params_error, setdown_error,
          effect_state.output, bootstrap.about_message, {-1, -1, -1, -1, -1},
          true, /*include_module_audit=*/false);
      if (!ok) error_kind = "selector_error";
      if (!checkpoint_written) protocol_violation = true;
    };
    if (plugin_index != current_index ||
        requested_plugin_data_selector != current_plugin_data_selector) {
      // Swap to plugins[N] (design §4.2): the same column as the render
      // swap (GLOBAL_SETDOWN -> quiesce -> unload -> load -> GLOBAL_SETUP).
      // BIB teardown is session-global and deliberately NOT run here; it
      // runs once in finish_session above.
      wr::ModuleAuditSnapshot pre_unload;
      int32_t outgoing_index = -1;
      if (current_module) {
        if (current_entry) {
          hooks.dispose_arbitrary_defaults(current_entry, effect_state.input,
                                           effect_state.output);
          // GLOBAL_SETDOWN pairs the setup the inspect column opened, but the
          // column already ran its own setdown for a successful setup; only
          // an unpaired setup is set down here.
          if (current_setdown_pending &&
              hooks.invoke_global_setdown(current_entry,
                                          effect_state.input.data(),
                                          effect_state.output.data()) != 0) {
            std::cerr << "stage:cluster_swap step=global_setdown error="
                      << GetLastError() << "\n" << std::flush;
            swap_failure = true;
            break;
          }
          current_setdown_pending = false;
        }
        // Per-swap quiescence barrier: no swap hook is registered on this
        // path, so the barrier is the terminal-audit owner's trivial pass.
        // The in-place session records the snapshot without judging it
        // (record, never enforce, issue #751).
        pre_unload = wr::capture_module_audit();
        // Deferred release (issue #474): the outgoing plug-in image is
        // retired, not freed — its logical teardown already happened and it
        // stays mapped until process exit. Later snapshots keep listing it
        // (declared in the manifest), and the audit union stays monotonic.
        outgoing_index = current_index;
        current_module = nullptr;
        current_entry = nullptr;
        current_index = -1;
      }
      HMODULE module = load_manifest_plugin(plugin_index);
      if (!module) {
        std::cerr << "stage:cluster_swap step=load_plugin index="
                  << plugin_index << " kind=" << load_error_kind
                  << " error=" << GetLastError() << "\n" << std::flush;
        if (outgoing_index >= 0)
          wr::record_module_audit_epoch(static_cast<uint32_t>(outgoing_index),
                                        std::move(pre_unload),
                                        wr::capture_module_audit());
        error_kind = load_error_kind;
        std::string reply =
            "{\"v\":1,\"type\":\"inspect_done\",\"plugin_index\":" +
            std::to_string(plugin_index) + ",\"request_index\":" +
            std::to_string(request_index) + ",\"status\":\"error\"" +
            ",\"error_kind\":\"" + error_kind + "\"}";
        if (!pipes.write_message(reply)) {
          protocol_violation = true;
          break;
        }
        continue;
      }
      wr::ModuleAuditSnapshot post_load = wr::capture_module_audit();
      if (outgoing_index >= 0)
        wr::record_module_audit_epoch(static_cast<uint32_t>(outgoing_index),
                                      std::move(pre_unload), post_load);
      else if (!session_post_load_recorded)
        // First successful load: the launch never loaded a plug-in, so this
        // is the session's baseline post_load (design §5 epoch model). The
        // latch keeps a later load after an in-place load failure from
        // overwriting the baseline.
        audit.post_load = post_load;
      session_post_load_recorded = true;
      current_module = module;
      current_index = plugin_index;
      current_plugin_data_selector = requested_plugin_data_selector;
      hooks.set_plugin_file_path(
          cluster::plugin_path(manifest, static_cast<std::size_t>(plugin_index))
              .wstring());
      // Entrypoint resolution follows the launch rules; a failure is
      // plug-in-local (design §4.2) and the session continues.
      PiplEntrypoint pipl_entrypoint =
          discover_effect_entrypoint(current_module);
      current_entrypoint_kind = pipl_entrypoint.kind;
      if (pipl_entrypoint.kind == PiplPluginKind::Effect)
        current_entry = reinterpret_cast<DiscoveryEffectEntry>(
            GetProcAddress(current_module, pipl_entrypoint.symbol.c_str()));
      else
        current_entry = nullptr;
      if (current_entry) {
        activate_plugin_string_table(current_module, aex_string_table,
                                     hooks.load_aex_string_table);
        // U.dll init for PIN-era closures, once per mapping (#362, #1063).
        hooks.initialize_legacy_support_libraries();
        hooks.publish_effect_ref_object();
        // Attribute the BEE facade counters to this column. Opened here and
        // not at the plug-in swap: the swap first runs the OUTGOING
        // plug-in's GLOBAL_SETDOWN and arbitrary-data disposal, whose facade
        // calls belong to that plug-in, and a re-inspect of the current
        // plug-in takes no swap at all (issue #1264).
        wr::bee_facade::begin_attribution_window();
        if (!wr::cluster_effect_state::reset_member_mask_scene()) {
          swap_failure = true;
          break;
        }
        inspect_column();
      } else {
        current_global_error = -1;
        error_kind = "entrypoint_unresolved";
        // The one-shot path preserves this PiPL classification on stderr so
        // callers can route genuine AEGPs to the AEGP initializer.  A
        // DiscoverySession has no stderr-derived per-member diagnostics, so
        // carry the same bounded classification in its partial report.
        report_json = unresolved_entrypoint_report_json(pipl_entrypoint.kind);
      }
    } else if (!current_entry) {
      // Re-inspect of a plug-in whose entrypoint never resolved.
      error_kind = "entrypoint_unresolved";
      report_json = unresolved_entrypoint_report_json(current_entrypoint_kind);
    } else {
      // Re-inspect of the current plug-in: set down only an unpaired setup
      // (the previous inspect column already set a successful one down),
      // then the same inspect column again, matching a fresh one-shot process.
      if (current_setdown_pending) {
        hooks.invoke_global_setdown(current_entry, effect_state.input.data(),
                                    effect_state.output.data());
        current_setdown_pending = false;
      }
      // Attribute the BEE facade counters to this column. Opened here and
      // not at the plug-in swap: the swap first runs the OUTGOING
      // plug-in's GLOBAL_SETDOWN and arbitrary-data disposal, whose facade
      // calls belong to that plug-in, and a re-inspect of the current
      // plug-in takes no swap at all (issue #1264).
      wr::bee_facade::begin_attribution_window();
      if (!wr::cluster_effect_state::reset_member_mask_scene()) {
        swap_failure = true;
        break;
      }
      inspect_column();
    }

    if (protocol_violation) break;
    // Embed the report as a JSON value: the one-shot report ends with a
    // newline, which must not travel inside the message.
    while (!report_json.empty() &&
           (report_json.back() == '\n' || report_json.back() == '\r'))
      report_json.pop_back();
    std::string reply = "{\"v\":1,\"type\":\"inspect_done\",\"plugin_index\":" +
        std::to_string(plugin_index) + ",\"request_index\":" +
        std::to_string(request_index) + ",\"status\":\"" +
        (error_kind.empty() ? "ok" : "error") + "\"";
    if (!error_kind.empty()) reply += ",\"error_kind\":\"" + error_kind + "\"";
    if (!report_json.empty()) reply += ",\"report\":" + report_json;
    reply += "}";
    if (!pipes.write_message(reply)) {
      protocol_violation = true;
      break;
    }
  }

  if (protocol_violation) return finish_session(23);
  if (swap_failure) return finish_session(25);
  return finish_session(0);
}

}  // namespace aexcompat::l2_detail
