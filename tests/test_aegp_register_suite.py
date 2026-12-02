"""Behavioral coverage for PF-safe and AEGP Register Suite providers."""

import subprocess

from _native_selftest import ROOT, command


def test_aegp_register_suite_native_selftest():
    argv = command(
        "worker_aegp_register_suite_selftest.exe",
        override_variable="AEXCOMPAT_REGISTER_SUITE_SELFTEST",
    )
    completed = subprocess.run(
        argv,
        cwd=ROOT,
        text=True,
        capture_output=True,
        timeout=30,
        check=False,
    )
    assert completed.returncode == 0, completed.stderr or completed.stdout
