"""Verify unpacked release artifacts: Godot game -> Hub approval -> packaged Agent."""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
import zipfile

from desktop_delivery_support import (
    OwnedProcesses, PlayerHarness, assert_ports_closed, assert_private_acl, check_hashes,
    extract_verified, read_json, records, wait_for,
)

ROOT = Path(__file__).resolve().parents[1]
MARKER = "G2A_DELIVERY_RECEIPT: "


def verify(release: Path, godot: Path) -> dict:
    release = release.resolve()
    digest = check_hashes(release)
    work_base = ROOT / "build/desktop-verification"
    work_base.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="run-", dir=work_base))
    for name in ("intelligent-hub-windows-x64.zip", "g2a-agent-windows-x64.zip", "godot-demo-v0.0.1.zip"):
        extract_verified(release / name, work)
    demo = work / "GodotDemo"
    extract_verified(release / "godot-plugin-v0.0.1.zip", demo)
    # The test driver comes from the exact source archive shipped with these binaries.
    with zipfile.ZipFile(release / "corresponding-source.zip") as source:
        path = "interaction-origin/gdscript/demo_project/tests/delivery_scenario.gd"
        scenario = source.read(path)
    (demo / "tests").mkdir(exist_ok=True)
    (demo / "tests/delivery_scenario.gd").write_bytes(scenario)
    runtime = work / "data/hub.runtime.json"
    runtime.parent.mkdir()
    control = work / "control.json"
    stop = work / "agent.stop"
    events = work / "agent-events.jsonl"
    game_log = work / "godot.log"
    env = {**os.environ, "G2A_HUB_RUNTIME_FILE": str(runtime), "G2A_DELIVERY_CONTROL_FILE": str(control)}
    env.pop("PYTHONPATH", None)
    env.pop("G2A_LLM_API_KEY", None)
    baseline_path = Path(os.environ.get("LOCALAPPDATA", str(work))) / "G2A/hub.runtime.json"
    baseline = baseline_path.read_bytes() if baseline_path.exists() else None
    owned = OwnedProcesses()
    receipt = {
        "started_at": datetime.now(timezone.utc).isoformat(), "release_manifest_sha256": digest,
        "workspace": str(work), "checks": [], "status": "failed",
        "player_approval": "automated isolated fixture, not manual user acceptance",
        "external_llm": "unverified; reference planner only",
    }
    checks = receipt["checks"]

    def control_phase(phase: str, seq: int):
        temporary = control.with_suffix(".tmp")
        temporary.write_text(json.dumps({"phase": phase, "seq": seq}), encoding="utf-8")
        temporary.replace(control)

    def game_event(event: str):
        return next((item for item in reversed(records(game_log, MARKER)) if item.get("event") == event), None)

    def agent_event(event: str):
        return next((item for item in reversed(records(events)) if item.get("event") == event), None)

    def queue_receipt(state: str, queue_id: str | None = None):
        return next((
            item for item in reversed(records(events))
            if item.get("event") == "receipt" and item.get("state") == state
            and (queue_id is None or item.get("queue_id") == queue_id)
        ), None)

    try:
        # Verify an enabled addon in an empty project as well as the packaged playable demo.
        empty = work / "EmptyPluginProject"
        empty.mkdir()
        extract_verified(release / "godot-plugin-v0.0.1.zip", empty)
        (empty / "project.godot").write_text(
            'config_version=5\n[application]\nconfig/name="G2A plugin install check"\n'
            '[editor_plugins]\nenabled=PackedStringArray("res://addons/g2a_origin/plugin.cfg")\n',
            encoding="utf-8",
        )
        for project in (empty, demo):
            result = subprocess.run(
                [str(godot), "--headless", "--path", str(project), "--editor", "--quit"],
                env=env, capture_output=True, text=True, encoding="utf-8", timeout=90,
            )
            output = result.stdout + result.stderr
            (work / (project.name + "-import.log")).write_text(output, encoding="utf-8")
            assert result.returncode == 0 and "ERROR:" not in output, output
        checks.append("fresh-project plugin enable and packaged demo import")
        hub_command = [
            str(work / "Hub/intelligent-hub.exe"), "-desktop", "-runtime-file", str(runtime),
            "-open-dashboard=false", "-stdin-control", "-print-ports-json",
        ]
        hub = owned.start(hub_command, work / "hub.log", env, work)
        wait_for(lambda: runtime.exists() and Path(str(runtime) + ".pairing.json").exists(), "Hub pairing publication", [hub])
        manifest = read_json(runtime)
        assert manifest["pid"] == hub.pid
        assert "origin_token" not in manifest and "core_token" not in manifest
        assert_private_acl(Path(str(runtime) + ".pairing.json"))
        player = PlayerHarness(manifest["dashboard_url"])
        duplicate = subprocess.run(hub_command, capture_output=True, timeout=15, env=env)
        assert duplicate.returncode != 0 and hub.poll() is None, "Second Hub overwrote an active desktop instance"
        checks.append("private pairing, live instance ownership and duplicate launch rejection")
        game = owned.start(
            [str(godot), "--headless", "--path", str(demo), "--script", "res://tests/delivery_scenario.gd"],
            game_log, env, demo,
        )
        ready = wait_for(lambda: game_event("ready"), "Godot capability/full ACK", [hub, game])
        assert ready["world"]["gold"] == 500
        checks.append("real Godot -> authenticated Hub capabilities and full baseline ACK")
        agent = owned.start([
            str(work / "g2a-agent/g2a-agent.exe"), "--headless", "--runtime-file", str(runtime),
            "--slot", "slot-godot-demo", "--event-log", str(events), "--stop-file", str(stop), "--duration", "240",
        ], work / "agent.log", env, work)
        prompts = wait_for(lambda: player.pending("scope_prompts"), "Player scope prompt", [hub, game, agent])
        assert not player.request("/trusted/status")["sessions"], "Session ran before approval"
        # Deliberately exceed the old SDK's 8-second timeout.
        time.sleep(9)
        assert player.decide_scope(prompts[0], True)["ok"]
        connected = wait_for(lambda: agent_event("connected"), "Agent authorized after delayed approval", [hub, game, agent])
        session_id = connected["session_id"]
        checks.append("manual-gate contract: no preapproval execution; approval after 9 seconds succeeds")
        control_phase("chest", 1)
        chest = wait_for(lambda: game_event("chest_completed"), "Actual Godot sustained move + chest effect", [hub, game, agent])
        assert chest["world"]["gold"] == 550 and chest["world"]["chest_opened"]
        chest_receipt = wait_for(lambda: queue_receipt("completed"), "Chest terminal receipt", [hub, game, agent])
        checks.append("packaged Agent -> Hub -> Godot sustained move and chest, gold 500 -> 550")
        control_phase("workshop", 2)
        prompts = wait_for(lambda: player.pending("queue_prompts"), "Workshop player confirmation", [hub, game, agent])
        assert game_event("workshop_requested")["world"]["gold"] == 550
        rejected_id = prompts[0]["queue_id"]
        assert player.decide_queue(prompts[0], False)["ok"]
        wait_for(lambda: queue_receipt("cancelled", rejected_id), "Rejected queue terminal receipt", [hub, game, agent])
        assert not game_event("workshop_completed"), "Rejected spend nevertheless took effect"
        control_phase("workshop", 3)
        rejected_retry = wait_for(lambda: agent_event("request_rejected"), "Visible refusal cooldown", [hub, game, agent])
        assert rejected_retry["code"] == "resource_limit" and rejected_retry["http_status"] == 429
        assert not player.pending("queue_prompts"), "Refusal cooldown was bypassed"
        ledger = read_json(runtime.parent / "hub.ledger.json")
        cooldown_deadline = max(ledger["confirm_cooldowns"].values())
        wait_for(lambda: time.time() * 1000 > cooldown_deadline + 100, "Real refusal cooldown expiry", [hub, game, agent], timeout=65)
        assert not game_event("workshop_completed"), "Rejected spend took effect during cooldown"
        control_phase("workshop", 4)
        prompts = wait_for(lambda: player.pending("queue_prompts"), "Workshop new explicit player retry", [hub, game, agent])
        approved_id = prompts[0]["queue_id"]
        assert approved_id != rejected_id
        assert player.decide_queue(prompts[0], True)["ok"]
        workshop = wait_for(lambda: game_event("workshop_completed"), "Actual purchase and production resume", [hub, game, agent])
        assert workshop["world"]["gold"] == 510
        assert workshop["world"]["timber"] == 0 and workshop["world"]["bench_running"]
        wait_for(lambda: queue_receipt("completed", approved_id), "Workshop terminal receipt", [hub, game, agent])
        ledger = read_json(runtime.parent / "hub.ledger.json")
        for queue_id, state in ((chest_receipt["queue_id"], "completed"), (rejected_id, "cancelled"), (approved_id, "completed")):
            assert next(q for q in ledger["queues"].values() if q["queue_id"] == queue_id)["state"] == state
        receipt["queue_states"] = {chest_receipt["queue_id"]: "completed", rejected_id: "cancelled", approved_id: "completed"}
        checks.append("queue reject has no effect; 60-second cooldown is enforced and surfaced; later approved command buys once, gold 550 -> 510")
        stop.touch()
        assert agent.wait(timeout=75) == 0
        stopped = agent_event("stopped")
        assert stopped and stopped["close_confirmed"], "Agent cannot prove session.close"
        status = player.request("/trusted/status")
        assert next(s for s in status["sessions"] if s["session_id"] == session_id)["state"] == "closed"
        checks.append("Agent exit and independent Hub readback of closed session")
        control_phase("stop", 5)
        assert game.wait(timeout=20) == 0
        assert game_event("stopped")["presence_acknowledged"]
        status = player.request("/trusted/status")
        assert not next(s for s in status["slots"] if s["slot_id"] == "slot-godot-demo")["player_online"]
        checks.append("Godot presence-offline ACK, independent Hub readback and process exit")
        # Restart the packaged game against the SAME live Hub and persistent slot.
        game_log = work / "godot-restarted.log"
        control_phase("chest", 6)
        game = owned.start(
            [str(godot), "--headless", "--path", str(demo), "--script", "res://tests/delivery_scenario.gd"],
            game_log, env, demo,
        )
        restarted = wait_for(lambda: game_event("ready"), "Godot restart online ACK", [hub, game])
        assert restarted["world"]["gold"] == 500
        assert restarted["epoch"] > ready["epoch"]
        status = player.request("/trusted/status")
        assert next(s for s in status["slots"] if s["slot_id"] == "slot-godot-demo")["player_online"]
        control_phase("stop", 7)
        assert game.wait(timeout=20) == 0
        assert game_event("stopped")["presence_acknowledged"]
        checks.append("same-Hub Godot restart obtains fresh epoch and acknowledged online/offline presence")
        # Keep the same SSE connection a real Dashboard opens alive during shutdown.
        with player.event_stream() as dashboard_stream:
            assert b"g2a-dashboard-stream-ready" in dashboard_stream.readline()
            hub.stdin.write("stop\n")
            hub.stdin.flush()
            assert hub.wait(timeout=15) == 0
            dashboard_stream.read()
        assert "shutdown server:" not in (work / "hub.log").read_text(encoding="utf-8")
        assert not runtime.exists() and not Path(str(runtime) + ".pairing.json").exists()
        assert_ports_closed([manifest[key] for key in ("origin_url", "core_url", "dashboard_url")])
        checks.append("Hub graceful exit, owned discovery cleanup and all listeners closed")
        assert baseline == (baseline_path.read_bytes() if baseline_path.exists() else None)
        checks.append("existing default Hub discovery untouched")
        receipt["status"] = "passed"
    except Exception as exc:
        receipt["error"] = f"{type(exc).__name__}: {exc}"
        raise
    finally:
        owned.cleanup()
        receipt["forced_cleanup_pids"] = owned.forced
        if owned.forced:
            receipt["status"] = "failed"
        receipt["finished_at"] = datetime.now(timezone.utc).isoformat()
        (release / "verification-receipt.json").write_text(
            json.dumps(receipt, ensure_ascii=False, indent=2) + "\n", encoding="utf-8",
        )
        print(json.dumps(receipt, ensure_ascii=False, indent=2), flush=True)
    return receipt


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release", required=True, type=Path)
    parser.add_argument("--godot", required=True, type=Path)
    args = parser.parse_args()
    verify(args.release, args.godot.resolve())


if __name__ == "__main__":
    main()
