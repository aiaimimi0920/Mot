"""Record real closed-loop LLM results, independently replaying every cube turn."""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
import zipfile

from cube_delivery_checks import (
    TERMINAL, check_level_isolation, check_model_evidence, check_packaged_sources, check_world,
    classify_result, ordered_session_queues, replay_execution,
)
from desktop_delivery_support import (
    OwnedProcesses, PlayerHarness, assert_ports_closed, assert_private_acl, check_hashes,
    extract_verified, read_json, records, wait_for,
)
from llm_delivery_audit import ModelAudit

ROOT = Path(__file__).resolve().parents[1]
MARKER = "G2A_CUBE_RECEIPT: "
SLOT = "slot-cube"
COMMAND = "复原魔方"


def parse_levels(value: str) -> list[int]:
    values = value.split(",")
    if not values or any(item.strip() not in {"1", "2", "3"} for item in values):
        raise argparse.ArgumentTypeError("--levels must contain comma-separated levels from 1,2,3")
    levels = [int(item) for item in values]
    if len(levels) != len(set(levels)):
        raise argparse.ArgumentTypeError("--levels must not repeat a level")
    return levels


def parse_llm_timeout(value: str) -> int:
    seconds = int(value)
    if not 1 <= seconds <= 120:
        raise argparse.ArgumentTypeError("--llm-timeout must be within 1..120 seconds")
    return seconds


def write_control(path: Path, phase: str, seq: int, command: str = "") -> None:
    temporary = path.with_suffix(".tmp")
    temporary.write_text(json.dumps({"phase": phase, "seq": seq, "command": command}), encoding="utf-8")
    # Godot briefly holds the destination open while polling. Retry publication
    # of this same command/sequence, never generate or resend a second command.
    for attempt in range(20):
        try:
            temporary.replace(path)
            return
        except PermissionError:
            if attempt == 19:
                raise
            time.sleep(0.05)


def read_ledger(path: Path) -> dict:
    """Tolerate brief Windows atomic-replace contention, not malformed JSON."""
    for attempt in range(20):
        try:
            return read_json(path)
        except (PermissionError, FileNotFoundError):
            if attempt == 19:
                raise
            time.sleep(0.05)


def run_level(result, work, godot, env, hub, owned, player, runtime, audit, save,
              request_profile, llm_timeout):
    level = result["level"]
    demo = work / "GodotCube"
    control = work / f"level-{level}-control.json"
    game_log, agent_log = work / f"level-{level}-godot.log", work / f"level-{level}-agent-events.jsonl"
    stop = work / f"level-{level}-agent.stop"
    local_env = {**env, "G2A_CUBE_LEVEL": str(level), "G2A_CUBE_CONTROL_FILE": str(control)}
    game = agent = None
    local_owned = OwnedProcesses()
    session_id = None
    call_start = len(audit.calls)
    result.update(command=COMMAND, cleanup_errors=[], game_log=str(game_log), agent_log=str(agent_log))
    sequence = 0

    def game_event(event):
        return next((row for row in reversed(records(game_log, MARKER)) if row.get("event") == event), None)

    def command(phase, text=""):
        nonlocal sequence
        sequence += 1
        write_control(control, phase, sequence, text)

    def observe():
        count = len([row for row in records(game_log, MARKER) if row.get("event") == "observed"])
        command("observe")
        def fresh():
            rows = [row for row in records(game_log, MARKER) if row.get("event") == "observed"]
            return rows[-1] if len(rows) > count else None
        return wait_for(fresh, "Current actual cube world", [hub, game])["world"]

    def stop_agent():
        if agent is None:
            return
        stop.touch()
        code = agent.wait(timeout=max(100, llm_timeout + 10))
        result["agent_exit_code"] = code
        stopped = next((row for row in reversed(records(agent_log)) if row.get("event") == "stopped"), None)
        assert stopped and stopped.get("session_close_state") == ("confirmed" if session_id else "no_session")
        if session_id:
            status = player.request("/trusted/status")
            assert next(item for item in status["sessions"] if item["session_id"] == session_id)["state"] == "closed"
        result["session_closed"] = bool(session_id)

    try:
        game = local_owned.start(
            [str(godot), "--headless", "--path", str(demo), "--script", "res://tests/cube_delivery.gd"],
            game_log, local_env, demo,
        )
        initial = wait_for(lambda: game_event("ready"), "Cube capabilities/full/online ACK", [hub, game])
        check_world(initial["world"])
        assert initial["world"]["moves"] == 0 and not initial["world"]["solved"]
        result.update(initial_world=initial["world"], epoch=initial["epoch"])
        save()
        assert not any((runtime.parent / ("agent-memory.db" + suffix)).exists()
                       for suffix in ("", "-wal", "-shm")), "Prior-level Agent memory was not isolated"
        agent = local_owned.start([
            str(work / "g2a-agent/g2a-agent.exe"), "--headless", "--runtime-file", str(runtime),
            "--slot", SLOT, "--planner", "llm", "--llm-url", audit.url, "--llm-model", audit.model,
            "--llm-request-profile", request_profile,
            "--llm-timeout", str(llm_timeout),
            "--event-log", str(agent_log), "--stop-file", str(stop), "--duration", "900",
        ], work / f"level-{level}-agent.log", {**env, "G2A_LLM_API_KEY": audit.token}, work)
        pending = wait_for(lambda: player.pending("scope_prompts"), "Player scope prompt", [hub, game, agent])
        assert player.decide_scope(pending[0], True)["ok"]
        connected = wait_for(
            lambda: next((row for row in records(agent_log) if row.get("event") == "connected"), None),
            "Standalone Agent connected", [hub, game, agent],
        )
        session_id = connected["session_id"]
        result["session_id"] = session_id
        ledger = read_ledger(runtime.parent / "hub.ledger.json")
        assert not ordered_session_queues(ledger, session_id)
        before_events = len(records(agent_log))
        command("solve", COMMAND)
        sent = wait_for(lambda: game_event("command_sent"), "Real cube player command", [hub, game])
        assert sent["world"] == initial["world"], "Command directly modified the cube"
        result["command_receipt"] = sent
        save()
        # Product goal budget is 600 seconds. Allow an in-flight real response
        # and explicit terminal event to finish rather than cutting off its evidence.
        deadline = time.monotonic() + 750
        reason = "timeout"
        queues = []
        while time.monotonic() < deadline:
            events = records(agent_log)[before_events:]
            queues = ordered_session_queues(read_ledger(runtime.parent / "hub.ledger.json"), session_id)
            if any(row.get("event") == "goal_finished" for row in events) and all(
                row["state"] in TERMINAL for row in queues
            ):
                reason = "goal_finished"
                break
            if any(row.get("event") in {"error", "request_rejected"} for row in events):
                reason = "agent_error"
                break
            if agent.poll() is not None or game.poll() is not None or hub.poll() is not None:
                reason = "process_exit"
                break
            time.sleep(0.1)
        result["wait_reason"] = reason
        if reason == "goal_finished":
            assert all(row["state"] in TERMINAL for row in queues), "Goal finished before queues settled"
        result["queues_before_agent_stop"] = queues
        result["world_before_agent_stop"] = observe()
        stop_agent()
        final = observe()
        result["final_world"] = final
        ledger = read_ledger(runtime.parent / "hub.ledger.json")
        queues = ordered_session_queues(ledger, session_id)
        result["queues"] = queues
        if reason == "goal_finished":
            assert queues == result["queues_before_agent_stop"], "Settled queue changed during Agent shutdown"
        result["actual_moves"] = records(game_log, "G2A_CUBE_MOVE: ")
        result["agent_errors"] = [row for row in records(agent_log)
                                  if row.get("event") in {"error", "request_rejected"}]
        replay = replay_execution(initial["world"], final, queues, result["actual_moves"], multi_round=True)
        result["replay"] = replay
        assert all(row["queue"]["epoch"] == initial["epoch"] for row in queues)
        view = ledger["slot_views"][SLOT]
        assert view["epoch"] == initial["epoch"] and view["state_brief"]["cube"] == final
        result["hub_final_world"] = view["state_brief"]["cube"]
        assert len([row for row in records(game_log, MARKER) if row.get("event") == "command_sent"]) == 1
        assert all(row["planner"] == "llm" for row in records(agent_log) if row.get("event") == "planned")
        model = check_model_evidence(audit.completed_calls(call_start), COMMAND, initial["world"], queues,
                                     events=records(agent_log)[before_events:], replay=replay)
        assert model["epoch"] == initial["epoch"], "Goal does not belong to the observed level epoch"
        result.update(replay=replay, model_evidence=model)
        result["status"] = classify_result(replay, model, reason, result["agent_errors"])
        if result["status"] == "solved":
            assert result["agent_exit_code"] == 0 and game_event("solved"), "Missing real solved receipt"
    except Exception as error:
        result.update(status="invalid_evidence", error=f"{type(error).__name__}: {error}")
    finally:
        if agent is not None and agent.poll() is None:
            try:
                stop_agent()
            except Exception as error:
                result["cleanup_errors"].append(f"Agent: {type(error).__name__}: {error}")
        if game is not None and game.poll() is None:
            try:
                observed = observe()
                if "final_world" in result:
                    assert observed == result["final_world"], "World changed after its verified terminal snapshot"
                result["final_world"] = observed
            except Exception as error:
                result["cleanup_errors"].append(f"Final observation: {type(error).__name__}: {error}")
            try:
                command("stop")
                assert game.wait(timeout=20) == 0
                assert game_event("stopped")["presence_acknowledged"]
                assert not next(row for row in player.request("/trusted/status")["slots"]
                                if row["slot_id"] == SLOT)["player_online"]
                result["offline_acknowledged"] = True
            except Exception as error:
                result["cleanup_errors"].append(f"Game: {type(error).__name__}: {error}")
        try:
            local_owned.cleanup()
        except Exception as error:
            result["cleanup_errors"].append(f"Forced cleanup: {type(error).__name__}: {error}")
            owned.items.extend(local_owned.items)
            owned.files.extend(local_owned.files)
        owned.forced.extend(local_owned.forced)
        result["forced_cleanup_pids"] = local_owned.forced
        if local_owned.forced:
            result["cleanup_errors"].append("One or more level processes required forced cleanup")
        result["agent_events"] = records(agent_log)
        result["actual_moves"] = records(game_log, "G2A_CUBE_MOVE: ")
        result["game_events"] = records(game_log, MARKER)
        result["game_errors"] = [line for line in game_log.read_text(encoding="utf-8").splitlines()
                                 if "ERROR:" in line] if game_log.exists() else []
        if session_id:
            try:
                ledger = read_ledger(runtime.parent / "hub.ledger.json")
                result["queues"] = ordered_session_queues(ledger, session_id)
                result["hub_final_world"] = ledger["slot_views"][SLOT]["state_brief"]["cube"]
            except Exception as error:
                result["cleanup_errors"].append(f"Ledger evidence: {type(error).__name__}: {error}")
        # Preserve each isolated run's own memory, rather than feeding a previous
        # level's answer into the next model request or deleting the evidence.
        if agent is not None and agent.poll() is not None:
            try:
                archived = []
                for suffix in ("", "-wal", "-shm"):
                    source = runtime.parent / ("agent-memory.db" + suffix)
                    if source.exists():
                        assert source.resolve().is_relative_to(work.resolve())
                        target = work / f"level-{level}-agent-memory.db{suffix}"
                        assert not target.exists()
                        source.rename(target)
                        archived.append(str(target))
                result["archived_agent_memory"] = archived
            except Exception as error:
                result["cleanup_errors"].append(f"Memory isolation: {type(error).__name__}: {error}")
        result["model_request_ids"] = [row.get("request_id") for row in audit.calls[call_start:]]
        result["goal_events"] = [row for row in result["agent_events"] if row.get("event", "").startswith("goal_")]
        if result["cleanup_errors"] or result["game_errors"]:
            result["status"] = "invalid_evidence"
        result["finished_at"] = datetime.now(timezone.utc).isoformat()
        save()


def verify(release: Path, godot: Path, llm_url: str, llm_model: str, levels: list[int],
           request_profile: str = "standard", llm_timeout: int = 60) -> int:
    release = release.resolve()
    base = ROOT / "build/desktop-verification"
    base.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="cube-", dir=base))
    receipt_path = release / f"cube-llm-verification-{work.name}.json"
    receipt = {
        "status": "failed", "started_at": datetime.now(timezone.utc).isoformat(), "workspace": str(work),
        "requested_levels": levels, "requested_model": llm_model, "levels": [],
        "llm_request_profile": request_profile,
        "llm_timeout_sec": llm_timeout,
        "planner": "real standalone LLM; bounded observation/action loop; no solver, fallback, answers, or scramble history",
        "goal_budget": {"max_rounds": 12, "max_actions": 96, "max_seconds": 600, "max_plan_steps": 8},
        "player_approval": "isolated automated fixture, not manual acceptance",
    }
    def save():
        receipt_path.write_text(json.dumps(receipt, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    save()
    owned, audit, hub, player, manifest = OwnedProcesses(), None, None, None, None
    runtime = work / "data/hub.runtime.json"
    baseline_path = Path(os.environ.get("LOCALAPPDATA", str(work))) / "G2A/hub.runtime.json"
    baseline = baseline_path.read_bytes() if baseline_path.exists() else None
    try:
        assert llm_url and llm_model, "A real model endpoint and model identifier are required"
        receipt["release_manifest_sha256"] = check_hashes(release)
        receipt["verifier_source_sha256"] = {
            name: hashlib.sha256((ROOT / "scripts" / name).read_bytes()).hexdigest()
            for name in ("verify_cube_delivery.py", "cube_delivery_checks.py", "llm_delivery_audit.py",
                         "desktop_delivery_support.py")
        }
        for archive in ("intelligent-hub-windows-x64.zip", "g2a-agent-windows-x64.zip", "godot-cube-v0.0.1.zip"):
            extract_verified(release / archive, work)
        demo = work / "GodotCube"
        receipt["package_checks"] = check_packaged_sources(release, demo)
        extract_verified(release / "godot-plugin-v0.0.1.zip", demo)
        (demo / "tests").mkdir(exist_ok=True)
        with zipfile.ZipFile(release / "corresponding-source.zip") as archive:
            driver = archive.read("interaction-origin/gdscript/demo_project/tests/cube_delivery.gd")
        (demo / "tests/cube_delivery.gd").write_bytes(driver)
        runtime.parent.mkdir()
        env = {**os.environ, "G2A_HUB_RUNTIME_FILE": str(runtime)}
        for name in ("PYTHONPATH", "G2A_LLM_API_KEY", "G2A_CUBE_LEVEL", "G2A_CUBE_CONTROL_FILE"):
            env.pop(name, None)
        audit = ModelAudit(llm_url, llm_model, os.environ.get("G2A_LLM_API_KEY", ""),
                           work / "model-calls.jsonl", request_prefix="g2a-cube-", max_calls=36,
                           upstream_timeout=max(90, llm_timeout + 10))
        audit.start()
        receipt["model_call_log"] = str(audit.log)
        imported = subprocess.run(
            [str(godot), "--headless", "--path", str(demo), "--editor", "--quit"],
            env=env, capture_output=True, encoding="utf-8", timeout=90,
        )
        output = imported.stdout + imported.stderr
        (work / "import.log").write_text(output, encoding="utf-8")
        assert imported.returncode == 0 and "ERROR:" not in output, output
        hub = owned.start([
            str(work / "Hub/intelligent-hub.exe"), "-desktop", "-runtime-file", str(runtime),
            "-open-dashboard=false", "-stdin-control",
        ], work / "hub.log", env, work)
        wait_for(lambda: runtime.exists() and Path(str(runtime) + ".pairing.json").exists(), "Hub ready", [hub])
        manifest = read_json(runtime)
        assert manifest["pid"] == hub.pid
        assert_private_acl(Path(str(runtime) + ".pairing.json"))
        player = PlayerHarness(manifest["dashboard_url"])
        for level in levels:
            result = {"level": level, "status": "running", "started_at": datetime.now(timezone.utc).isoformat()}
            receipt["levels"].append(result)
            save()
            try:
                run_level(result, work, godot, env, hub, owned, player, runtime, audit, save,
                          request_profile, llm_timeout)
                check_level_isolation(result, receipt["levels"][:-1])
            except Exception as error:
                result.update(status="invalid_evidence", outer_error=f"{type(error).__name__}: {error}",
                              finished_at=datetime.now(timezone.utc).isoformat())
            finally:
                save()
        receipt["status"] = "passed" if all(row["status"] == "solved" for row in receipt["levels"]) else "failed"
    except Exception as error:
        receipt["error"] = f"{type(error).__name__}: {error}"
    finally:
        try:
            if hub is not None and hub.poll() is None:
                if player:
                    with player.event_stream() as stream:
                        assert b"g2a-dashboard-stream-ready" in stream.readline()
                        hub.stdin.write("stop\n")
                        hub.stdin.flush()
                        assert hub.wait(timeout=15) == 0
                        stream.read()
                else:
                    hub.stdin.write("stop\n")
                    hub.stdin.flush()
                    assert hub.wait(timeout=15) == 0
            if hub is not None and hub.poll() is not None:
                assert hub.returncode == 0, f"Hub exited with {hub.returncode}"
            if manifest:
                assert not runtime.exists() and not Path(str(runtime) + ".pairing.json").exists()
                assert_ports_closed([manifest[key] for key in ("origin_url", "core_url", "dashboard_url")])
            assert baseline == (baseline_path.read_bytes() if baseline_path.exists() else None)
            receipt["hub_shutdown"] = "confirmed" if hub else "not_started"
        except Exception as error:
            receipt["status"] = "failed"
            receipt["shutdown_error"] = f"{type(error).__name__}: {error}"
        try:
            owned.cleanup()
        except Exception as error:
            receipt["status"] = "failed"
            receipt["cleanup_error"] = f"{type(error).__name__}: {error}"
        if audit:
            try:
                audit.close()
                receipt["model_audit_budget_rejections"] = [
                    row for row in records(audit.log) if row.get("event") == "audit_budget_rejected"
                ]
                assert not receipt["model_audit_budget_rejections"], "Recorder request budget was exceeded"
            except Exception as error:
                receipt["status"] = "failed"
                receipt["model_audit_shutdown_error"] = f"{type(error).__name__}: {error}"
        receipt["forced_cleanup_pids"] = owned.forced
        if owned.forced:
            receipt["status"] = "failed"
        receipt["finished_at"] = datetime.now(timezone.utc).isoformat()
        save()
        print(json.dumps(receipt, ensure_ascii=False, indent=2), flush=True)
    return 0 if receipt["status"] == "passed" else 1


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release", required=True, type=Path)
    parser.add_argument("--godot", required=True, type=Path)
    parser.add_argument("--llm-url", required=True)
    parser.add_argument("--llm-model", required=True)
    parser.add_argument("--llm-request-profile", choices=("standard", "minimal"), default="standard")
    parser.add_argument("--llm-timeout", type=parse_llm_timeout, default=60)
    parser.add_argument("--levels", type=parse_levels, default=[1, 2, 3])
    arguments = parser.parse_args()
    raise SystemExit(verify(arguments.release, arguments.godot.resolve(), arguments.llm_url,
                            arguments.llm_model, arguments.levels, arguments.llm_request_profile,
                            arguments.llm_timeout))
