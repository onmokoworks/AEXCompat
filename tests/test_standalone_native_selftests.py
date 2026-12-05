"""Execute standalone native self-tests that are part of the default build.

These binaries test production components directly, but historically nothing
launched them after CMake built them.  Keep every target visible as a separate
pytest node so a failing executable is named in CI rather than hidden behind a
single aggregate runner.
"""

import json
import subprocess

import pytest

from _native_selftest import (
    BUNDLED_SELFTEST_BINARY,
    BUNDLED_SELFTESTS,
    ROOT,
    command,
    locate,
    run,
)


@pytest.mark.parametrize(
    ("executable", "report_key", "expected"),
    (
        pytest.param(
            "aex_string_table_selftest.exe",
            "aex_string_table",
            {"readonly_sections_only": True, "duplicate_fail_closed": True},
            id="aex-string-table",
        ),
        pytest.param(
            "extended_inter_memory_selftest.exe",
            "extended_inter_memory",
            {
                "zero_size": True,
                "foreign_free_rejected": True,
                "failed_alloc_clears": True,
            },
            id="extended-inter-memory",
        ),
        pytest.param(
            "worker_report_json_selftest.exe",
            "worker_report_json",
            {
                "nonfinite_values": "null",
                "protocol_bytes": 16427,
                "protocol_fail_closed": True,
                "protocol_flushes": 1,
            },
            id="worker-report-json",
        ),
        pytest.param(
            "worker_pf_bad_callback_param_selftest.exe",
            "pf_bad_callback_param",
            {},
            id="worker-pf-bad-callback-param",
        ),
        pytest.param(
            "worker_aegp_pf_matte_selftest.exe",
            "aegp_pf_matte",
            {},
            id="worker-aegp-pf-matte",
        ),
        pytest.param(
            "worker_aegp_scene_model_selftest.exe",
            "scene_model",
            {
                "aligned_tokens": True,
                "cross_registry_rejected": True,
                "stale_token_reuse_rejected": True,
                "transaction_cancel_byte_invariant": True,
                "foreign_rejected": True,
            },
            id="worker-aegp-scene-model",
        ),
        pytest.param(
            "worker_suite_registry_selftest.exe",
            "suite_registry_bounds",
            {
                "maximum_input_name_bytes": 96,
                "maximum_telemetry_name_bytes": 64,
                "maximum_version": 65535,
                "maximum_timeline_events": 512,
                "fail_closed": True,
            },
            id="worker-suite-registry",
        ),
    ),
)
def test_json_standalone_selftest(executable, report_key, expected):
    report = run(executable, report_key)
    assert {key: report[key] for key in expected} == expected


def test_aegp_pf_matte_rejects_missing_owned_authority():
    completed = subprocess.run(
        [str(locate("worker_aegp_pf_matte_selftest.exe")), "--without-owned-resolution"],
        cwd=ROOT, capture_output=True, text=True, timeout=30,
    )
    # Removing the required ownership hook must fail configuration and the
    # matrix, rather than permit a wrong-depth fallback or print success.
    assert completed.returncode == 1, (completed.stdout, completed.stderr)
    assert not completed.stdout


@pytest.mark.parametrize(
    "executable",
    (
        pytest.param("l2_mode_execution_selftest.exe", id="l2-mode-execution"),
        pytest.param(
            "worker_aegp_entry_guard_selftest.exe",
            id="worker-aegp-entry-guard",
        ),
        pytest.param(
            "worker_aegp_init_runtime_selftest.exe",
            id="worker-aegp-init-runtime",
        ),
        pytest.param(
            "worker_cluster_effect_state_selftest.exe",
            id="worker-cluster-effect-state",
        ),
        pytest.param(
            "worker_handle_runtime_selftest.exe",
            id="worker-handle-runtime",
        ),
        pytest.param(
            "worker_openmp_policy_selftest.exe",
            id="worker-openmp-policy",
        ),
    ),
)
def test_exit_only_standalone_selftest(executable):
    completed = subprocess.run(
        command(executable),
        cwd=ROOT,
        capture_output=True,
        text=True,
        timeout=30,
    )
    assert completed.returncode == 0, {
        "executable": executable,
        "stdout": completed.stdout,
        "stderr": completed.stderr,
    }


def test_temporal_checkout_report_standalone_selftest():
    completed = subprocess.run(
        command("worker_temporal_checkout_report_selftest.exe"),
        cwd=ROOT,
        capture_output=True,
        text=True,
        timeout=30,
    )
    assert completed.returncode == 0, {
        "stdout": completed.stdout,
        "stderr": completed.stderr,
    }
    assert json.loads(completed.stdout) == {
        "rejected_temporal_param_checkouts": 17,
        "rejected_temporal_layer_checkouts": 17,
        "rejected_temporal_parameter_checkouts": 23,
    }


def test_bundled_native_selftests_dispatcher_lists_exact_registry_and_fails_closed():
    binary = locate(BUNDLED_SELFTEST_BINARY)
    listed = subprocess.run(
        [str(binary), "--list"],
        cwd=ROOT,
        capture_output=True,
        text=True,
        timeout=30,
    )
    assert listed.returncode == 0, listed.stderr
    suites = [line.strip() for line in listed.stdout.splitlines() if line.strip()]
    assert len(suites) == len(set(suites)), "duplicate suite in --list"
    assert frozenset(suites) == BUNDLED_SELFTESTS

    for bad_args in (
        [],
        ["nonexistent_selftest"],
        ["--list", "extra"],
        ["worker_openmp_policy_selftest", "unexpected_arg"],
    ):
        rejected = subprocess.run(
            [str(binary), *bad_args],
            cwd=ROOT,
            capture_output=True,
            text=True,
            timeout=30,
        )
        assert rejected.returncode == 2, (bad_args, rejected.stdout, rejected.stderr)
        assert not rejected.stdout
        assert "aex_native_selftests:" in rejected.stderr


def test_native_selftest_command_resolution_precedence(tmp_path, monkeypatch):
    import _native_selftest as ns

    monkeypatch.setattr(ns, "BUILD", tmp_path)
    bundled = tmp_path / ns.BUNDLED_SELFTEST_BINARY
    bundled.write_bytes(b"")
    stale_standalone = tmp_path / "worker_openmp_policy_selftest.exe"
    stale_standalone.write_bytes(b"")
    non_bundled = tmp_path / "worker_handle_runtime_selftest.exe"
    non_bundled.write_bytes(b"")

    # Bundled suite prefers aex_native_selftests.exe over any stale standalone binary.
    assert ns.command("worker_openmp_policy_selftest.exe", "--flag") == [
        str(bundled),
        "worker_openmp_policy_selftest",
        "--flag",
    ]

    # Explicit override variable wins when present, and fails closed when missing
    # without claiming default build directories were searched.
    override_exe = tmp_path / "custom_override.exe"
    override_exe.write_bytes(b"")
    monkeypatch.setenv("AEXCOMPAT_TEST_OVERRIDE", str(override_exe))
    assert ns.command(
        "worker_openmp_policy_selftest.exe",
        "--flag",
        override_variable="AEXCOMPAT_TEST_OVERRIDE",
    ) == [str(override_exe), "--flag"]

    missing_override = tmp_path / "does_not_exist.exe"
    monkeypatch.setenv("AEXCOMPAT_TEST_OVERRIDE", str(missing_override))
    assert (
        ns.command_optional(
            "worker_openmp_policy_selftest.exe",
            override_variable="AEXCOMPAT_TEST_OVERRIDE",
        )
        is None
    )
    with pytest.raises(AssertionError) as excinfo:
        ns.command(
            "worker_openmp_policy_selftest.exe",
            override_variable="AEXCOMPAT_TEST_OVERRIDE",
        )
    message = str(excinfo.value)
    assert str(missing_override) in message
    assert ns.BUNDLED_SELFTEST_BINARY not in message
    monkeypatch.delenv("AEXCOMPAT_TEST_OVERRIDE")

    # Non-bundled suite always resolves to its standalone binary, never the bundle.
    assert ns.command("worker_handle_runtime_selftest.exe", "--arg") == [
        str(non_bundled),
        "--arg",
    ]
