// Consolidated multi-dispatch runner for standalone native selftests (#1930).
// Each suite still runs in its own fresh process per invocation
// (`aex_native_selftests.exe <suite_name>`), preserving full process isolation
// while eliminating 26 redundant MSVC links against aex_worker_runtime_core_lib.

#include <iostream>
#include <string_view>

int selftest_worker_report_json_selftest();
int selftest_l2_mode_execution_selftest();
int selftest_worker_temporal_checkout_report_selftest();
int selftest_worker_pf_ansi_diagnostics_selftest();
int selftest_worker_classic_suite_report_selftest();
int selftest_worker_cluster_effect_state_selftest();
int selftest_worker_suite_registry_selftest();
int selftest_worker_aegp_scene_model_selftest();
int selftest_aex_string_table_selftest();
int selftest_worker_active_plugin_context_selftest();
int selftest_extended_inter_memory_selftest();
int selftest_worker_cross_thread_dispatch_world_selftest();
int selftest_worker_pf_bad_callback_param_selftest();
int selftest_worker_classic_execution_selftest();
int selftest_worker_output_coverage_selftest();
int selftest_host_audio_runtime_selftest();
int selftest_worker_effect_bootstrap_timing_selftest();
int selftest_worker_render_lifecycle_selftest();
int selftest_worker_classic_runtime_selftest();
int selftest_worker_openmp_policy_selftest();
int selftest_worker_legacy_support_init_selftest();
int selftest_worker_dvacore_main_thread_selftest();
int selftest_worker_bee_bib_installer_selftest();
int selftest_worker_sweetpea_bootstrap_selftest();
int selftest_worker_aegp_init_runtime_selftest();
int selftest_worker_aegp_register_suite_selftest();
int selftest_worker_companion_manifest_selftest();

namespace {

struct SuiteEntry {
  std::string_view name;
  int (*fn)();
};

constexpr SuiteEntry kSuites[] = {
    {"worker_report_json_selftest", &selftest_worker_report_json_selftest},
    {"l2_mode_execution_selftest", &selftest_l2_mode_execution_selftest},
    {"worker_temporal_checkout_report_selftest",
     &selftest_worker_temporal_checkout_report_selftest},
    {"worker_pf_ansi_diagnostics_selftest",
     &selftest_worker_pf_ansi_diagnostics_selftest},
    {"worker_classic_suite_report_selftest",
     &selftest_worker_classic_suite_report_selftest},
    {"worker_cluster_effect_state_selftest",
     &selftest_worker_cluster_effect_state_selftest},
    {"worker_suite_registry_selftest", &selftest_worker_suite_registry_selftest},
    {"worker_aegp_scene_model_selftest",
     &selftest_worker_aegp_scene_model_selftest},
    {"aex_string_table_selftest", &selftest_aex_string_table_selftest},
    {"worker_active_plugin_context_selftest",
     &selftest_worker_active_plugin_context_selftest},
    {"extended_inter_memory_selftest", &selftest_extended_inter_memory_selftest},
    {"worker_cross_thread_dispatch_world_selftest",
     &selftest_worker_cross_thread_dispatch_world_selftest},
    {"worker_pf_bad_callback_param_selftest",
     &selftest_worker_pf_bad_callback_param_selftest},
    {"worker_classic_execution_selftest",
     &selftest_worker_classic_execution_selftest},
    {"worker_output_coverage_selftest",
     &selftest_worker_output_coverage_selftest},
    {"host_audio_runtime_selftest", &selftest_host_audio_runtime_selftest},
    {"worker_effect_bootstrap_timing_selftest",
     &selftest_worker_effect_bootstrap_timing_selftest},
    {"worker_render_lifecycle_selftest",
     &selftest_worker_render_lifecycle_selftest},
    {"worker_classic_runtime_selftest",
     &selftest_worker_classic_runtime_selftest},
    {"worker_openmp_policy_selftest", &selftest_worker_openmp_policy_selftest},
    {"worker_legacy_support_init_selftest",
     &selftest_worker_legacy_support_init_selftest},
    {"worker_dvacore_main_thread_selftest",
     &selftest_worker_dvacore_main_thread_selftest},
    {"worker_bee_bib_installer_selftest",
     &selftest_worker_bee_bib_installer_selftest},
    {"worker_sweetpea_bootstrap_selftest",
     &selftest_worker_sweetpea_bootstrap_selftest},
    {"worker_aegp_init_runtime_selftest",
     &selftest_worker_aegp_init_runtime_selftest},
    {"worker_aegp_register_suite_selftest",
     &selftest_worker_aegp_register_suite_selftest},
    {"worker_companion_manifest_selftest",
     &selftest_worker_companion_manifest_selftest},
};

}  // namespace

int main(int argc, char** argv) {
  if (argc < 2) {
    std::cerr << "aex_native_selftests: missing suite name\n";
    return 2;
  }
  const std::string_view suite = argv[1];
  if (suite == "--list") {
    if (argc != 2) {
      std::cerr << "aex_native_selftests: unexpected arguments for --list\n";
      return 2;
    }
    for (const auto& entry : kSuites) std::cout << entry.name << '\n';
    return 0;
  }
  for (const auto& entry : kSuites) {
    if (entry.name == suite) {
      if (argc != 2) {
        std::cerr << "aex_native_selftests: unexpected arguments for suite '"
                  << suite << "'\n";
        return 2;
      }
      return entry.fn();
    }
  }
  std::cerr << "aex_native_selftests: unknown suite '" << suite << "'\n";
  return 2;
}
