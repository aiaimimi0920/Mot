"""Own an isolated packaged trio while native UI is exercised by the tester."""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time

from desktop_delivery_support import OwnedProcesses, check_hashes, extract_verified, read_json, wait_for

ROOT = Path(__file__).resolve().parents[1]


def check_game_import(godot, demo, env, result):
    def output_text(value):
        # TimeoutExpired can carry partial bytes even in text mode.
        return value.decode("utf-8", errors="replace") if isinstance(value, bytes) else value or ""

    try:
        imported = subprocess.run(
            [str(godot), "--headless", "--path", str(demo), "--editor", "--quit"],
            capture_output=True, encoding="utf-8", timeout=90, env=env,
        )
    except subprocess.TimeoutExpired as exc:
        result.update(failure_stage="godot_import", godot_import={
            "exit_code": None, "timeout_seconds": exc.timeout,
            "stdout": output_text(exc.stdout), "stderr": output_text(exc.stderr),
        })
        raise
    if imported.returncode != 0 or "ERROR:" in imported.stdout + imported.stderr:
        result.update(failure_stage="godot_import", godot_import={
            "exit_code": imported.returncode, "stdout": imported.stdout, "stderr": imported.stderr,
        })
        raise RuntimeError("Godot import failed; see gui-lifecycle-receipt.json")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release", required=True, type=Path)
    parser.add_argument("--godot", required=True, type=Path)
    args = parser.parse_args()
    release = args.release.resolve()
    check_hashes(release)
    base = ROOT / "build/desktop-verification"
    base.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="gui-", dir=base))
    for name in ("intelligent-hub-windows-x64.zip", "g2a-agent-windows-x64.zip", "godot-demo-v0.0.1.zip"):
        extract_verified(release / name, work)
    runtime = work / "data/hub.runtime.json"
    runtime.parent.mkdir()
    env = {**os.environ, "G2A_HUB_RUNTIME_FILE": str(runtime)}
    env.pop("G2A_LLM_API_KEY", None)
    env.pop("PYTHONPATH", None)
    owned = OwnedProcesses()
    result = {"workspace": str(work), "status": "failed"}
    try:
        hub = owned.start([
            str(work / "Hub/intelligent-hub.exe"), "-desktop", "-runtime-file", str(runtime),
            "-open-dashboard=false", "-stdin-control",
        ], work / "hub.log", env, work)
        wait_for(runtime.exists, "GUI fixture Hub", [hub])
        demo = work / "GodotDemo"
        check_game_import(args.godot, demo, env, result)
        game = owned.start([str(args.godot), "--path", str(demo)], work / "godot.log", env, demo)
        agent = owned.start([
            str(work / "g2a-agent/g2a-agent.exe"), "--runtime-file", str(runtime),
        ], work / "agent.log", env, work)
        state = {
            **read_json(runtime), "workspace": str(work), "game_pid": game.pid, "agent_pid": agent.pid,
        }
        (work / "gui-fixture.json").write_text(json.dumps(state, indent=2), encoding="utf-8")
        print("GUI_FIXTURE=" + str(work), flush=True)
        # The tester closes Agent and game through their actual UI, not this helper.
        deadline = time.monotonic() + 600
        while game.poll() is None or agent.poll() is None:
            if hub.poll() is not None or time.monotonic() >= deadline:
                raise TimeoutError("GUI fixture did not finish within its owned lifetime")
            time.sleep(0.2)
        assert agent.returncode == 0 and game.returncode == 0
        hub.stdin.write("stop\n")
        hub.stdin.flush()
        assert hub.wait(15) == 0
        assert not runtime.exists() and not Path(str(runtime) + ".pairing.json").exists()
        result["status"] = "passed"
    finally:
        owned.cleanup()
        result["forced_cleanup_pids"] = owned.forced
        if owned.forced:
            result["status"] = "failed"
        (work / "gui-lifecycle-receipt.json").write_text(
            json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8",
        )
        print(json.dumps({key: value for key, value in result.items() if key != "godot_import"},
                         ensure_ascii=False), flush=True)


if __name__ == "__main__":
    main()
