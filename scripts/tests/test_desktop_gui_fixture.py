"""Import-gate receipt tests: no real processes, desktop, pairing or network."""
from contextlib import ExitStack, redirect_stdout
from io import StringIO
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import desktop_gui_fixture as fixture


class GuiImportReceiptTests(unittest.TestCase):
    def failed_import(self, outcome):
        build = fixture.ROOT.resolve() / "build"
        self.assertTrue(build.resolve().is_relative_to(fixture.ROOT.resolve()))
        build.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir=build) as tmp, ExitStack() as stack:
            root = Path(tmp)
            for attr in ("check_hashes", "extract_verified", "wait_for"):
                stack.enter_context(patch.object(fixture, attr))
            stack.enter_context(patch.object(fixture, "ROOT", root))
            stack.enter_context(patch.object(fixture, "os", SimpleNamespace(environ={})))
            stack.enter_context(patch.object(sys, "argv", ["fixture", "--release", tmp, "--godot", "fake.exe"]))
            owned = stack.enter_context(patch.object(fixture, "OwnedProcesses")).return_value
            owned.forced = []
            run = stack.enter_context(patch.object(fixture.subprocess, "run"))
            if isinstance(outcome, Exception):
                run.side_effect = outcome
            else:
                run.return_value = outcome
            with redirect_stdout(StringIO()), self.assertRaises((RuntimeError, subprocess.TimeoutExpired)):
                fixture.main()
            owned.start.assert_called_once()  # Only the mocked Hub; no game or Agent launch.
            owned.cleanup.assert_called_once()
            receipt_path, = root.rglob("gui-lifecycle-receipt.json")
            receipt = json.loads(receipt_path.read_text(encoding="utf-8"))
            self.assertEqual(receipt["status"], "failed")
            self.assertEqual(receipt["failure_stage"], "godot_import")
            return receipt["godot_import"]

    def test_exit_zero_with_engine_error_retains_both_streams(self):
        result = self.failed_import(subprocess.CompletedProcess([], 0, "scan complete\n", "ERROR: 夹具资源缺失\n"))
        self.assertEqual(result, {"exit_code": 0, "stdout": "scan complete\n", "stderr": "ERROR: 夹具资源缺失\n"})

    def test_nonzero_without_error_marker_retains_exit_code(self):
        result = self.failed_import(subprocess.CompletedProcess([], 7, "aborted", ""))
        self.assertEqual(result["exit_code"], 7)
        self.assertEqual(result["stdout"], "aborted")

    def test_timeout_preserves_partial_output_without_inventing_exit_code(self):
        result = self.failed_import(subprocess.TimeoutExpired([], 90, output="中途".encode(), stderr=b""))
        self.assertIsNone(result["exit_code"])
        self.assertEqual(result["timeout_seconds"], 90)
        self.assertEqual(result["stdout"], "中途")

    def test_clean_import_does_not_claim_gui_success(self):
        receipt = {"status": "failed"}
        with patch.object(fixture.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, "OK", "")):
            fixture.check_game_import("fake.exe", "fixture-project", {}, receipt)
        self.assertEqual(receipt, {"status": "failed"})
