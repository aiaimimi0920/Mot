"""The Godot GUI process exit code alone must never produce a false green."""

import importlib.util
from pathlib import Path
import subprocess
import unittest
from unittest.mock import patch


spec = importlib.util.spec_from_file_location(
    "verify_matrix", Path(__file__).resolve().parents[1] / "verify_v0_0_1_all.py"
)
runner = importlib.util.module_from_spec(spec)
spec.loader.exec_module(runner)


class GodotReceiptTests(unittest.TestCase):
    def run_logs(self, first="", second="", code=0):
        results = [
            subprocess.CompletedProcess([], 0, "", first),
            subprocess.CompletedProcess([], code, second, ""),
        ]
        with patch.object(runner.subprocess, "run", side_effect=results), patch("builtins.print"):
            runner.verify_godot("local-test-godot")

    def test_accepts_expected_injected_failure_with_receipt(self):
        self.run_logs(second=(
            "GODOT_REGRESSIONS: 106 checks; PASS\n"
            'ERROR: Condition "!is_inside_tree()" is true. Returning: ERR_UNCONFIGURED\n'
        ))

    def test_zero_exit_does_not_hide_import_script_error(self):
        with self.assertRaises(RuntimeError):
            self.run_logs(first="SCRIPT ERROR: Parse Error\n")

    def test_receipt_does_not_hide_unexpected_engine_error(self):
        with self.assertRaises(RuntimeError):
            self.run_logs(second="GODOT_REGRESSIONS: 106 checks; PASS\nERROR: Unexpected engine failure\n")

    def test_requires_success_receipt(self):
        with self.assertRaises(RuntimeError):
            self.run_logs(second="Godot started\n")

    def test_nonzero_exit_is_failure_even_with_receipt(self):
        with self.assertRaises(RuntimeError):
            self.run_logs(second="GODOT_REGRESSIONS: 106 checks; PASS\n", code=1)


if __name__ == "__main__":
    unittest.main()
