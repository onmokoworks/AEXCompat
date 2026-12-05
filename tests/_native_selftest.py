"""Runner for the native self-test executables built out of `minihost/`.

These self-tests exercise host functions with fakes - no plug-in, no AEX, no
worker process - and print one JSON object (or exit 0) saying whether they
passed. Most suites are consolidated into `aex_native_selftests.exe <suite>`
(#1930) while self-reexec and custom-stub suites remain standalone binaries.
The Python side only has to resolve the command, run it, and read that result
back, keeping build-layout knowledge (Ninja flat vs multi-config subdirectory)
in one place.
"""

import json
import os
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BUILD = ROOT / "target" / "minihost-build"
# Ninja puts the binary flat; a multi-config generator puts it under the config
# directory. CI uses Ninja, so the flat path comes first - which is also the
# order every wrapper but one already used. A tree carrying both a stale flat
# binary and a fresh multi-config one runs the flat one; that is a stale-build
# hazard in either order, and one order everywhere beats two.
CONFIGURATIONS = (None, "Release", "RelWithDebInfo")

# Suites consolidated into `aex_native_selftests.exe <suite_name>` (#1930).
# Self-reexec `wmain` selftests and custom-stub selftests remain standalone.
BUNDLED_SELFTEST_BINARY = "aex_native_selftests.exe"
BUNDLED_SELFTESTS = frozenset({
    "worker_report_json_selftest",
    "l2_mode_execution_selftest",
    "worker_temporal_checkout_report_selftest",
    "worker_pf_ansi_diagnostics_selftest",
    "worker_classic_suite_report_selftest",
    "worker_cluster_effect_state_selftest",
    "worker_suite_registry_selftest",
    "worker_aegp_scene_model_selftest",
    "aex_string_table_selftest",
    "worker_active_plugin_context_selftest",
    "extended_inter_memory_selftest",
    "worker_cross_thread_dispatch_world_selftest",
    "worker_pf_bad_callback_param_selftest",
    "worker_classic_execution_selftest",
    "worker_output_coverage_selftest",
    "host_audio_runtime_selftest",
    "worker_effect_bootstrap_timing_selftest",
    "worker_render_lifecycle_selftest",
    "worker_classic_runtime_selftest",
    "worker_openmp_policy_selftest",
    "worker_legacy_support_init_selftest",
    "worker_dvacore_main_thread_selftest",
    "worker_bee_bib_installer_selftest",
    "worker_sweetpea_bootstrap_selftest",
    "worker_aegp_init_runtime_selftest",
    "worker_aegp_register_suite_selftest",
    "worker_companion_manifest_selftest",
})


def _suite_name(name: str) -> str:
    return name[:-4] if name.lower().endswith(".exe") else name


def candidates(name: str, override_variable: str | None = None) -> list[Path]:
    """Where the named self-test binary may be, most likely first.

    `override_variable` names an environment variable that, when set, points at
    the binary directly - for a caller that builds it somewhere else.
    """
    configured = os.environ.get(override_variable) if override_variable else None
    found = [Path(configured)] if configured else []
    return found + [
        BUILD / name if configuration is None else BUILD / configuration / name
        for configuration in CONFIGURATIONS
    ]


def locate_optional(name: str, override_variable: str | None = None) -> Path | None:
    """`locate` for callers that have a fallback when the build is absent."""
    for candidate in candidates(name, override_variable):
        if candidate.is_file():
            return candidate
    return None


def locate(name: str, override_variable: str | None = None) -> Path:
    searched = candidates(name, override_variable)
    for candidate in searched:
        if candidate.is_file():
            return candidate
    raise AssertionError(
        "missing self-test binary, looked in: "
        + ", ".join(str(candidate) for candidate in searched)
    )


def command_optional(
    name: str, *args: str, override_variable: str | None = None
) -> list[str] | None:
    """Return the argv to run `name`, or None if no built binary is present."""
    configured = os.environ.get(override_variable) if override_variable else None
    if configured:
        candidate = Path(configured)
        return [str(candidate), *args] if candidate.is_file() else None
    suite = _suite_name(name)
    if suite in BUNDLED_SELFTESTS:
        # Prefer the consolidated runner over any stale pre-#1930 standalone
        # binary that CMake/Ninja may have left behind in target/minihost-build.
        bundled = locate_optional(BUNDLED_SELFTEST_BINARY)
        if bundled is not None:
            return [str(bundled), suite, *args]
    standalone = locate_optional(name)
    if standalone is not None:
        return [str(standalone), *args]
    return None


def command(name: str, *args: str, override_variable: str | None = None) -> list[str]:
    """Return the argv to run `name`, failing closed if no built binary exists."""
    argv = command_optional(name, *args, override_variable=override_variable)
    if argv is not None:
        return argv
    configured = os.environ.get(override_variable) if override_variable else None
    if configured:
        searched = [Path(configured)]
    elif _suite_name(name) in BUNDLED_SELFTESTS:
        searched = candidates(BUNDLED_SELFTEST_BINARY) + candidates(name)
    else:
        searched = candidates(name)
    raise AssertionError(
        "missing self-test binary, looked in: "
        + ", ".join(str(candidate) for candidate in searched)
    )


def run(name: str, report_key: str, override_variable: str | None = None) -> dict:
    """Run the named self-test and return its report, asserting it passed."""
    completed = subprocess.run(
        command(name, override_variable=override_variable),
        cwd=ROOT,
        capture_output=True,
        text=True,
        timeout=30,
    )
    assert completed.returncode == 0, completed.stderr
    report = json.loads(completed.stdout)
    assert report[report_key] == "passed", report
    return report


# The worker self-tests are the other family: they run inside the worker binary
# itself rather than in a standalone fake, so the route the worker was asked to
# serve is part of what they exercise -- `is_render_worker()` and friends gate
# behaviour in about forty places. Running one on all three routes is therefore
# three configurations, not the same thing three times.
WORKER = "aex_worker.exe"
WORKER_KINDS = ("discovery", "classic", "smart")


def worker_self_test(selector: str, *, timeout: int = 30) -> dict[str, dict]:
    """Run one worker self-test on every route; returns `{kind: report}`.

    Until #1495 this was three executables and every caller carried its own
    copy of the loop over their names. The names are gone -- one binary picks
    its route from `--kind` -- and the loop lives here so a route added or
    renamed does not have to be found in eighteen files.
    """
    worker = locate(WORKER)
    reports: dict[str, dict] = {}
    for kind in WORKER_KINDS:
        completed = subprocess.run(
            [str(worker), "--kind", kind, selector],
            cwd=ROOT,
            capture_output=True,
            text=True,
            timeout=timeout,
        )
        assert completed.returncode == 0, (
            f"{selector} failed on the {kind} route: "
            + (completed.stderr or completed.stdout)
        )
        reports[kind] = json.loads(completed.stdout)
    return reports
