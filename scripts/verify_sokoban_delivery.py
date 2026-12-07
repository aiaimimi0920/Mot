"""Run the shipped Sokoban game, standalone Hub and standalone Agent on two boards."""
from __future__ import annotations

import argparse
import hashlib
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import subprocess
import tempfile
import zipfile

from desktop_delivery_support import (
    OwnedProcesses, PlayerHarness, assert_ports_closed, assert_private_acl,
    check_hashes, extract_verified, read_json, records, wait_for,
)
from sokoban_delivery_checks import check_move_records, check_packaged_sources, replay_queue
from llm_delivery_audit import ModelAudit

ROOT = Path(__file__).resolve().parents[1]
MARKER = "G2A_SOKOBAN_RECEIPT: "
SLOT = "slot-sokoban"


def run_level(level, work, godot, env, hub, owned, player, runtime, audit=None):
    demo = work / "GodotSokoban"
    control = work / f"level-{level}-control.json"
    game_log = work / f"level-{level}-godot.log"
    agent_log = work / f"level-{level}-agent-events.jsonl"
    stop = work / f"level-{level}-agent.stop"
    env = {
        **env, "G2A_SOKOBAN_LEVEL": str(level), "G2A_SOKOBAN_CONTROL_FILE": str(control),
    }

    def game_event(event):
        return next((r for r in reversed(records(game_log, MARKER)) if r.get("event") == event), None)

    def agent_event(event):
        return next((r for r in reversed(records(agent_log)) if r.get("event") == event), None)

    def command(phase, seq, text=""):
        temporary = control.with_suffix(".tmp")
        temporary.write_text(json.dumps({"phase": phase, "seq": seq, "command": text}), encoding="utf-8")
        temporary.replace(control)

    game = owned.start(
        [str(godot), "--headless", "--path", str(demo), "--script", "res://tests/sokoban_delivery.gd"],
        game_log, env, demo,
    )
    initial = wait_for(lambda: game_event("ready"), "Sokoban capabilities/full/online ACK", [hub, game])
    assert initial["world"]["moves"] == 0 and initial["world"]["won"] is False
    planner_args = (
        ["--planner", "llm", "--llm-url", audit.url, "--llm-model", audit.model]
        if audit else ["--planner", "heuristic"]
    )
    agent_env = {**env, "G2A_LLM_API_KEY": audit.token} if audit else env
    agent = owned.start([
        str(work / "g2a-agent/g2a-agent.exe"), "--headless", "--runtime-file", str(runtime),
        "--slot", SLOT, *planner_args, "--event-log", str(agent_log),
        "--stop-file", str(stop), "--duration", "200",
    ], work / f"level-{level}-agent.log", agent_env, work)
    pending = wait_for(lambda: player.pending("scope_prompts"), "Player scope prompt", [hub, game, agent])
    assert player.decide_scope(pending[0], True)["ok"]
    connected = wait_for(lambda: agent_event("connected"), "Standalone Agent connected", [hub, game, agent])
    session_id = connected["session_id"]
    ledger = read_json(runtime.parent / "hub.ledger.json")
    assert not any(q["session_id"] == session_id for q in ledger["queues"].values())
    text = (
        "请把所有箱子推到目标点，完成推箱子关卡"
        if level == 1 else "帮我解开这关推箱子，把两个箱子全部推到目标上"
    )
    if audit:
        text = "帮我完成推箱子"
    command("solve", 1, text)
    sent = wait_for(lambda: game_event("command_sent"), "Real player command", [hub, game, agent])
    assert sent["world"] == initial["world"], "Sending a command changed the board directly"
    won = wait_for(lambda: game_event("won"), "Actual Sokoban victory", [hub, game, agent], timeout=120)
    terminal = wait_for(
        lambda: next((r for r in records(agent_log) if r.get("event") == "receipt" and r.get("state") == "completed"), None),
        "Agent completed queue receipt", [hub, game, agent],
    )
    assert not [r for r in records(agent_log) if r.get("event") in ("error", "request_rejected")]
    ledger = read_json(runtime.parent / "hub.ledger.json")
    queues = [q for q in ledger["queues"].values() if q["session_id"] == session_id]
    assert len(queues) == 1, "One command must not generate duplicate or superseding queues"
    queue = queues[0]
    assert queue["queue_id"] == terminal["queue_id"]
    assert queue["queue"]["epoch"] == initial["epoch"]
    directions = replay_queue(initial["world"], won["world"], queue)
    check_move_records(records(game_log, "G2A_SOKOBAN_MOVE: "), directions, won["world"])
    assert ledger["slot_views"][SLOT]["state_brief"]["sokoban"] == won["world"]
    assert ledger["slot_views"][SLOT]["epoch"] == initial["epoch"]
    assert len([r for r in records(game_log, MARKER) if r.get("event") == "command_sent"]) == 1
    model_evidence = audit.check_plan(text, directions, initial["world"]) if audit else None
    assert all(r["planner"] == ("llm" if audit else "heuristic")
               for r in records(agent_log) if r.get("event") == "planned")
    stop.touch()
    assert agent.wait(timeout=90 if audit else 75) == 0
    assert agent_event("stopped")["session_close_state"] == "confirmed"
    status = player.request("/trusted/status")
    assert next(s for s in status["sessions"] if s["session_id"] == session_id)["state"] == "closed"
    closed_ledger = read_json(runtime.parent / "hub.ledger.json")
    closed_queues = [q for q in closed_ledger["queues"].values() if q["session_id"] == session_id]
    assert closed_queues == queues, "Agent generated or changed a queue after its completed receipt"
    command("stop", 2)
    assert game.wait(timeout=20) == 0
    assert game_event("stopped")["presence_acknowledged"]
    assert not next(s for s in player.request("/trusted/status")["slots"] if s["slot_id"] == SLOT)["player_online"]
    assert "ERROR:" not in game_log.read_text(encoding="utf-8")
    return {
        "level": level, "command": text, "epoch": initial["epoch"], "session_id": session_id,
        "queue_id": queue["queue_id"], "queue_state": "completed", "directions": directions,
        "initial_world": initial["world"], "final_world": won["world"],
        "independent_rule_replay": "passed", "actual_move_records": len(directions),
        "session_closed": True, "offline_acknowledged": True,
        "model_evidence": model_evidence,
    }


def verify(release: Path, godot: Path, llm_url="", llm_model=""):
    release = release.resolve()
    digest = check_hashes(release)
    base = ROOT / "build/desktop-verification"
    base.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="sokoban-", dir=base))
    for archive in ("intelligent-hub-windows-x64.zip", "g2a-agent-windows-x64.zip", "godot-sokoban-v0.0.1.zip"):
        extract_verified(release / archive, work)
    demo = work / "GodotSokoban"
    package_checks = check_packaged_sources(release, demo)
    # Reinstall the shipped addon, rather than substituting a worktree SDK.
    extract_verified(release / "godot-plugin-v0.0.1.zip", demo)
    (demo / "tests").mkdir(exist_ok=True)
    with zipfile.ZipFile(release / "corresponding-source.zip") as archive:
        driver = archive.read("interaction-origin/gdscript/demo_project/tests/sokoban_delivery.gd")
    (demo / "tests/sokoban_delivery.gd").write_bytes(driver)
    runtime = work / "data/hub.runtime.json"
    runtime.parent.mkdir()
    env = {**os.environ, "G2A_HUB_RUNTIME_FILE": str(runtime)}
    for name in ("PYTHONPATH", "G2A_LLM_API_KEY", "G2A_SOKOBAN_CONTROL_FILE", "G2A_SOKOBAN_LEVEL"):
        env.pop(name, None)
    baseline_path = Path(os.environ.get("LOCALAPPDATA", str(work))) / "G2A/hub.runtime.json"
    baseline = baseline_path.read_bytes() if baseline_path.exists() else None
    receipt = {
        "status": "failed", "started_at": datetime.now(timezone.utc).isoformat(),
        "release_manifest_sha256": digest, "workspace": str(work), "levels": [],
        "planner": "standalone Agent bounded BFS; no hardcoded solution or external LLM",
        "player_approval": "isolated automated fixture, not manual acceptance",
        "package_checks": package_checks,
        "verifier_source_sha256": {
            name: hashlib.sha256((ROOT / "scripts" / name).read_bytes()).hexdigest()
            for name in ("verify_sokoban_delivery.py", "llm_delivery_audit.py",
                         "sokoban_delivery_checks.py", "desktop_delivery_support.py")
        },
    }
    owned = OwnedProcesses()
    audit = ModelAudit(llm_url, llm_model, os.environ.get("G2A_LLM_API_KEY", ""),
                       work / "model-calls.jsonl") if llm_url else None
    if audit:
        receipt["planner"] = "standalone generic LLM; no heuristic fallback, solver, code tools, or answer hints"
        receipt["requested_model"] = llm_model
        receipt["model_call_log"] = str(audit.log)
        audit.start()
    try:
        result = subprocess.run(
            [str(godot), "--headless", "--path", str(demo), "--editor", "--quit"],
            env=env, capture_output=True, encoding="utf-8", timeout=90,
        )
        output = result.stdout + result.stderr
        (work / "import.log").write_text(output, encoding="utf-8")
        assert result.returncode == 0 and "ERROR:" not in output, output
        hub = owned.start([
            str(work / "Hub/intelligent-hub.exe"), "-desktop", "-runtime-file", str(runtime),
            "-open-dashboard=false", "-stdin-control",
        ], work / "hub.log", env, work)
        wait_for(lambda: runtime.exists() and Path(str(runtime) + ".pairing.json").exists(), "Hub ready", [hub])
        manifest = read_json(runtime)
        assert manifest["pid"] == hub.pid
        assert_private_acl(Path(str(runtime) + ".pairing.json"))
        player = PlayerHarness(manifest["dashboard_url"])
        for level in (1, 2):
            result = run_level(level, work, godot, env, hub, owned, player, runtime, audit)
            if receipt["levels"]:
                assert result["epoch"] > receipt["levels"][-1]["epoch"]
                assert result["initial_world"]["board"] != receipt["levels"][-1]["initial_world"]["board"]
            receipt["levels"].append(result)
        with player.event_stream() as stream:
            assert b"g2a-dashboard-stream-ready" in stream.readline()
            hub.stdin.write("stop\n")
            hub.stdin.flush()
            assert hub.wait(timeout=15) == 0
            stream.read()
        assert "shutdown server:" not in (work / "hub.log").read_text(encoding="utf-8")
        assert not runtime.exists() and not Path(str(runtime) + ".pairing.json").exists()
        assert_ports_closed([manifest[k] for k in ("origin_url", "core_url", "dashboard_url")])
        assert baseline == (baseline_path.read_bytes() if baseline_path.exists() else None)
        receipt["status"] = "passed"
    except Exception as exc:
        receipt["error"] = f"{type(exc).__name__}: {exc}"
        raise
    finally:
        owned.cleanup()
        if audit:
            audit.close()
        receipt["forced_cleanup_pids"] = owned.forced
        if owned.forced:
            receipt["status"] = "failed"
        receipt["finished_at"] = datetime.now(timezone.utc).isoformat()
        name = ("sokoban-llm-verification-" + work.name + ".json") if audit else "sokoban-verification-receipt.json"
        (release / name).write_text(
            json.dumps(receipt, ensure_ascii=False, indent=2) + "\n", encoding="utf-8",
        )
        print(json.dumps(receipt, ensure_ascii=False, indent=2), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release", required=True, type=Path)
    parser.add_argument("--godot", required=True, type=Path)
    parser.add_argument("--llm-url", default="")
    parser.add_argument("--llm-model", default="")
    arguments = parser.parse_args()
    verify(arguments.release, arguments.godot.resolve(), arguments.llm_url, arguments.llm_model)
