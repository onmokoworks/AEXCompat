"""Behavioral validation of the authenticated companion manifest parser."""

import subprocess

from _native_selftest import ROOT, command


def test_companion_manifest_rejects_shape_identity_and_bound_mutations():
    argv = command(
        "worker_companion_manifest_selftest.exe",
        override_variable="AEXCOMPAT_COMPANION_MANIFEST_SELFTEST",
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
