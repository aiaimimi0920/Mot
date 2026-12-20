"""Use real Windows process handles, but never start an installed service."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch


@unittest.skipUnless(os.name == "nt", "Win32 process ownership")
class WorkerOwnership(unittest.TestCase):
    def test_historical_and_future_parent_pid_matches_are_not_children(self):
        from sherpa_children import owned_pids
        command = [sys.executable, "-B", "-c", "import time; time.sleep(20)"]
        with subprocess.Popen(command) as parent, subprocess.Popen(command) as during:
            try:
                parent.kill()
                parent.wait(timeout=5)
                with subprocess.Popen(command) as later:
                    try:
                        names = {pid: "same.exe" for pid in (os.getpid(), during.pid, later.pid)}
                        with patch("sherpa_children.child_snapshot", return_value=names):
                            self.assertEqual(owned_pids(parent), {during.pid: "same.exe"})
                    finally:
                        later.kill()
            finally:
                parent.kill()
                during.kill()

    def test_cancel_stops_only_assigned_process_and_real_child(self):
        from sherpa_children import owned_pids, probe_job
        command = """
import pathlib, subprocess, sys, time
marker = pathlib.Path(sys.argv[1])
deadline = time.monotonic() + 10
while not marker.is_file() and time.monotonic() < deadline:
    time.sleep(.02)
if marker.is_file():
    subprocess.run([sys.executable, '-B', '-c', 'import time; time.sleep(12)'])
"""
        with tempfile.TemporaryDirectory() as tmp:
            marker = Path(tmp) / "assigned"
            with subprocess.Popen([sys.executable, "-B", "-c", command, marker]) as proc:
                with self.assertRaises(subprocess.TimeoutExpired):
                    with probe_job(proc):
                        marker.touch()
                        deadline = time.monotonic() + 5
                        while not owned_pids(proc):
                            self.assertLess(time.monotonic(), deadline)
                            time.sleep(.02)
                        proc.wait(timeout=.05)
                self.assertIsNotNone(proc.poll())
                self.assertEqual(owned_pids(proc), {})
