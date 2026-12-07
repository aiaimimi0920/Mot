"""Independent Singmaster strip replay for delivery evidence, never a cube solver."""
from __future__ import annotations

from collections import Counter
import hashlib
import json
from pathlib import Path
import zipfile

FACES = "URFDLB"
MOVES = tuple(face + suffix for face in FACES for suffix in ("", "'", "2"))
TERMINAL = {"completed", "failed", "aborted", "cancelled", "declined", "rejected", "expired"}
# Clockwise source-to-destination strip cycles, each face viewed from outside.
# Unlike the game, this implementation uses no sticker coordinates or 3D rotation.
STRIPS = {
    "U": (("F", (0, 1, 2)), ("L", (0, 1, 2)), ("B", (0, 1, 2)), ("R", (0, 1, 2))),
    "R": (("U", (2, 5, 8)), ("B", (6, 3, 0)), ("D", (2, 5, 8)), ("F", (2, 5, 8))),
    "F": (("U", (6, 7, 8)), ("R", (0, 3, 6)), ("D", (2, 1, 0)), ("L", (8, 5, 2))),
    "D": (("F", (6, 7, 8)), ("R", (6, 7, 8)), ("B", (6, 7, 8)), ("L", (6, 7, 8))),
    "L": (("U", (0, 3, 6)), ("F", (0, 3, 6)), ("D", (0, 3, 6)), ("B", (8, 5, 2))),
    "B": (("U", (0, 1, 2)), ("L", (6, 3, 0)), ("D", (8, 7, 6)), ("R", (2, 5, 8))),
}


def apply_turn(faces: dict[str, str], move: str) -> dict[str, str]:
    """Return a new six-face state after one legal move; U2 is one game action."""
    assert move in MOVES, f"Unsupported cube turn: {move!r}"
    assert set(faces) == set(FACES) and all(isinstance(faces[f], str) and len(faces[f]) == 9 for f in FACES)
    result = dict(faces)
    face = move[0]
    for _ in range(2 if move.endswith("2") else 3 if move.endswith("'") else 1):
        previous = result
        updated = {key: list(value) for key, value in previous.items()}
        updated[face] = [previous[face][i] for i in (6, 3, 0, 7, 4, 1, 8, 5, 2)]
        cycle = STRIPS[face]
        for index, (source, source_indices) in enumerate(cycle):
            destination, destination_indices = cycle[(index + 1) % 4]
            for old, new in zip(source_indices, destination_indices):
                updated[destination][new] = previous[source][old]
        result = {key: "".join(value) for key, value in updated.items()}
    return result


def is_solved(faces: dict[str, str]) -> bool:
    return all(value == value[4] * 9 for value in faces.values())


def check_world(world: dict) -> None:
    assert set(world) == {"format", "faces", "moves", "solved"}, "Unexpected or hidden cube state fields"
    assert world["format"] == "rubik/facelets-v1"
    faces = world["faces"]
    assert isinstance(faces, dict) and set(faces) == set(FACES)
    assert all(isinstance(faces[f], str) and len(faces[f]) == 9 for f in FACES)
    centers = {faces[face][4] for face in FACES}
    assert len(centers) == 6 and Counter("".join(faces.values())) == Counter({color: 9 for color in centers})
    assert type(world["moves"]) is int and world["moves"] >= 0
    assert type(world["solved"]) is bool and world["solved"] == is_solved(faces)


def check_level_isolation(current: dict, previous: list[dict]) -> None:
    if "initial_world" not in current:
        return
    for prior in previous:
        if "initial_world" not in prior:
            continue
        assert current["initial_world"]["faces"] != prior["initial_world"]["faces"], "Levels reused an initial cube"
        assert current["epoch"] > prior["epoch"], "Cube level epoch did not increase"


def check_packaged_sources(release: Path, demo: Path) -> dict:
    manifest = json.loads((release / "release-manifest.json").read_text(encoding="utf-8"))
    required = {
        "intelligent-hub-windows-x64.zip", "g2a-agent-windows-x64.zip", "godot-cube-v0.0.1.zip",
        "godot-plugin-v0.0.1.zip", "corresponding-source.zip",
    }
    assert required <= set(manifest["artifact_sha256"]), "Required delivery artifact is missing from manifest"
    project = (demo / "project.godot").read_text(encoding="utf-8")
    assert 'run/main_scene="res://scenes/cube.tscn"' in project
    with zipfile.ZipFile(release / "godot-plugin-v0.0.1.zip") as archive:
        expected = {name: archive.read(name) for name in archive.namelist()
                    if name.startswith("addons/g2a_origin/") and not name.endswith("/")}
    actual = {path.relative_to(demo).as_posix(): path.read_bytes()
              for path in (demo / "addons/g2a_origin").rglob("*") if path.is_file()}
    assert expected and expected == actual, "Bundled cube addon differs from independent plugin"
    hashes = manifest["source_sha256"]
    with zipfile.ZipFile(release / "corresponding-source.zip") as archive:
        assert len(archive.namelist()) == len(hashes) and set(archive.namelist()) == set(hashes)
        for name, digest in hashes.items():
            assert hashlib.sha256(archive.read(name)).hexdigest() == digest, f"Source mismatch: {name}"
    return {"addon_files": len(expected), "source_files": len(hashes), "default_scene": "cube.tscn"}


def step_move(step: dict) -> str:
    assert step["method_id"] == "#30" and step["actor"] == "player", "Unexpected capability or actor"
    assert set(step["args"]) == {"move"} and step["args"]["move"] in MOVES, "Invalid cube action arguments"
    return step["args"]["move"]


def replay_execution(initial: dict, final: dict, queues: list[dict], moves: list[dict],
                     *, multi_round: bool = False) -> dict:
    """Check settled execution, including honest zero/partial execution; never solve."""
    check_world(initial)
    check_world(final)
    assert initial["moves"] == 0 and not initial["solved"], "Initial delivery board must be genuinely scrambled"
    assert len(queues) <= (12 if multi_round else 1), "Unsupported queue count"
    planned, succeeded, successful_receipts, boundaries = [], [], [], []
    queue_ids = [row["queue_id"] for row in queues]
    assert len(set(queue_ids)) == len(queue_ids), "Duplicate queue evidence"
    state = "no_queue"
    for queue_index, queue in enumerate(queues):
        state = queue["state"]
        assert state in TERMINAL, f"Queue did not settle: {state}"
        assert queue["queue"]["trigger"] == "player_command"
        if multi_round:
            assert queue["queue"]["supersedes"] is (queue_index == 0)
        steps, receipts = queue["queue"]["steps"], queue["step_receipts"]
        assert 0 < len(steps) <= (8 if multi_round else 32)
        assert len(receipts) <= len(steps) and (multi_round or len(receipts) == len(steps))
        receipt_by_index = {row["step_index"]: row for row in receipts}
        assert len(receipt_by_index) == len(receipts) and all(
            type(index) is int and 0 <= index < len(steps) for index in receipt_by_index
        )
        count_before = len(succeeded)
        stopped = False
        for index, step in enumerate(steps):
            assert step["step_index"] == index
            planned.append(step_move(step))
            receipt = receipt_by_index.get(index)
            if receipt is None:
                stopped = True
                continue
            assert receipt["method_id"] == "#30" and receipt["actor"] == "player"
            assert receipt["state"] in {"succeeded", "failed", "cancelled", "aborted", "unknown"}
            if receipt["state"] == "succeeded":
                assert not stopped, "Successful execution after a terminal failed/cancelled step"
                succeeded.append(planned[-1])
                successful_receipts.append(receipt)
            else:
                stopped = True
        if state == "completed":
            assert len(succeeded) - count_before == len(steps), "Completed queue includes unsuccessful steps"
        boundaries.append((queue["queue_id"], count_before, len(succeeded)))
    assert len(planned) <= (96 if multi_round else 32), "Action budget exceeded"
    assert len(moves) == len(succeeded), "Actual game actions do not match successful Hub step receipts"
    ids = [move.get("execution_id") for move in moves]
    assert all(isinstance(value, str) and value for value in ids) and len(set(ids)) == len(ids)
    faces, worlds = dict(initial["faces"]), [initial]
    for index, (record, expected) in enumerate(zip(moves, succeeded), 1):
        assert record["move"] == expected
        faces = apply_turn(faces, expected)
        world = {"format": "rubik/facelets-v1", "faces": faces, "moves": index, "solved": is_solved(faces)}
        check_world(record["world"])
        assert record["world"] == world, "Actual intermediate cube state differs from independent strip replay"
        if multi_round:
            assert successful_receipts[index - 1].get("effect_summary") == {
                "move": expected, "moves": index, "solved": world["solved"],
            }, "Hub effect_summary differs from actual game action"
        worlds.append(world)
    expected_final = {"format": "rubik/facelets-v1", "faces": faces,
                      "moves": len(succeeded), "solved": is_solved(faces)}
    assert final == expected_final, "Final cube state contains unaccounted changes"
    return {"queue_state": state, "planned_moves": planned, "executed_moves": succeeded,
            "independent_rule_replay": "passed", "solved": final["solved"],
            "queues": [{"queue_id": key, "before_world": worlds[start], "after_world": worlds[end],
                        "executed_actions": end - start} for key, start, end in boundaries]}


def model_input(record: dict, command: str) -> dict:
    request = record["request"]
    assert not request.get("tools") and not request.get("stream")
    messages = request["messages"]
    assert len(messages) == 2 and messages[0]["role"] == "system" and messages[1]["role"] == "user"
    text = messages[1]["content"]
    if isinstance(text, list):
        assert len(text) == 1 and text[0]["type"] == "text"
        text = text[0]["text"]
    assert isinstance(text, str)
    data = json.loads(text.split("<UNTRUSTED_GAME_DATA>\n", 1)[1].split("\n</UNTRUSTED_GAME_DATA>", 1)[0])
    def reject_hints(value):
        if isinstance(value, dict):
            forbidden = {"scramble", "scramble_moves", "solution", "solution_moves", "move_history", "turn_history"}
            assert not forbidden.intersection(str(key).lower() for key in value), "Model received hidden answer/history fields"
            for item in value.values():
                reject_hints(item)
        elif isinstance(value, list):
            for item in value:
                reject_hints(item)
    reject_hints(data)
    assert data["player_command"] == command == "复原魔方"
    assert not data.get("recalled_memories"), "Model input contains prior-run memory"
    check_world(data["state_brief"]["cube"])
    return data


def check_model_evidence(calls: list[dict], command: str, initial: dict, queues: list[dict],
                         *, events: list[dict] | None = None, replay: dict | None = None) -> dict:
    if events is not None:
        assert replay is not None
        return check_goal_evidence(calls, command, initial, queues, events, replay)
    assert len(calls) == 1, "Expected one real model call; multi-call continuation is not verified"
    record = calls[0]
    data = model_input(record, command)
    assert data["state_brief"]["cube"] == initial, "Model did not receive the observed initial cube"
    assert not data.get("recent_step_outcomes") and not data.get("recalled_memories"), "Initial model input contains prior-run hints"
    return model_answer(record, queues)


def model_answer(record: dict, queues: list[dict]) -> dict:
    evidence = {key: record.get(key) for key in (
        "request_id", "response_id", "returned_model", "request_sha256", "response_sha256", "status",
        "error_type", "response_parse_error", "agent_disconnected_before_response",
    )}
    evidence["model_outcome"] = "failed"
    if record.get("status") != 200 or record.get("error_type") or record.get("agent_disconnected_before_response"):
        assert not queues, "A failed model request unexpectedly generated a queue"
        return evidence
    try:
        content = record["content"].strip()
        if content.startswith("```"):
            content = "\n".join(content.splitlines()[1:-1])
        plan = json.loads(content)
        assert isinstance(plan, dict) and isinstance(plan["steps"], list)
        assert isinstance(plan.get("plan_summary", ""), str) and len(plan.get("plan_summary", "")) <= 1000
        assert isinstance(plan.get("intent_summary", ""), str)
    except (AttributeError, KeyError, TypeError, ValueError, AssertionError):
        assert not queues, "Malformed model answer unexpectedly generated a queue"
        evidence["model_outcome"] = "invalid_answer"
        return evidence
    evidence["goal_status"] = plan.get("goal_status")
    evidence["plan_summary"] = plan.get("plan_summary", "")
    if plan.get("goal_status") not in {"continue", "completed", "blocked"}:
        assert not queues, "Model answer with invalid goal status acquired a queue"
        evidence["model_outcome"] = "invalid_plan"
        return evidence
    if not plan["steps"]:
        assert not queues
        evidence["model_outcome"] = "blocked" if plan.get("goal_status") == "blocked" else "empty_plan"
        return evidence
    try:
        proposed = [step_move(step) for step in plan["steps"]]
    except (AssertionError, KeyError, TypeError):
        assert not queues, "An illegal model step was accepted by the Hub"
        evidence["model_outcome"] = "invalid_plan"
        return evidence
    evidence["proposed_moves"] = proposed
    if queues:
        assert len(queues) == 1
        accepted = [step_move(step) for step in queues[0]["queue"]["steps"]]
        assert proposed == accepted, "Hub action queue differs from the real model answer"
        evidence["model_outcome"] = "accepted"
    else:
        evidence["model_outcome"] = "not_submitted"
    return evidence


def ordered_session_queues(ledger: dict, session_id: str) -> list[dict]:
    table = ledger["queues"]
    order = ledger.get("queue_order", [])
    assert len(order) == len(set(order)) and all(key in table for key in order)
    selected = [table[key] for key in order if table[key]["session_id"] == session_id]
    assert len(selected) == sum(row["session_id"] == session_id for row in table.values()), "Missing queue_order entry"
    return selected


def receipt_facts(rows: list[dict]) -> list[dict]:
    """Go omits absent optional fields; Python dataclasses serialize them as null."""
    return [{key: value for key, value in row.items() if value is not None} for row in rows]


def check_goal_evidence(calls, command, initial, queues, events, replay) -> dict:
    """Bind each real model round to its observation and optional unique queue."""
    assert 1 <= len(calls) <= 12, "Real model call budget exceeded or no actual inference"
    request_ids = [row["request_id"] for row in calls]
    assert len(set(request_ids)) == len(request_ids), "Repeated model request evidence"
    started = [row for row in events if row.get("event") == "goal_started"]
    finished = [row for row in events if row.get("event") == "goal_finished"]
    assert len(started) == 1 and len(finished) <= 1, "Missing or duplicate goal lifecycle"
    start = started[0]
    goal_id, epoch = start["goal_id"], start["epoch"]
    assert isinstance(goal_id, str) and goal_id and start["objective"] == command
    assert start["budget"] == {"max_rounds": 12, "max_actions": 96, "max_seconds": 600, "max_plan_steps": 8}
    if "timestamp_ms" in start:
        assert all(start["timestamp_ms"] <= row["started_at_ms"] <= start["timestamp_ms"] + 600_000
                   for row in calls), "Inference started outside the product goal deadline"
    terminal = finished[0] if finished else {"status": "interrupted"}
    assert terminal["status"] in {
        "completion_claimed", "blocked", "exhausted", "superseded", "cancelled",
        "revoked", "error", "stopped", "interrupted",
    }, "Unknown goal terminal status"
    observations, plans, settlements = {}, {}, {}
    positions = {id(row): index for index, row in enumerate(events)}
    for row in events:
        name = row.get("event")
        if name not in {"goal_observation", "goal_plan", "goal_settled", "goal_finished"}:
            continue
        assert row["goal_id"] == goal_id, "Another goal contaminated this session"
        assert positions[id(row)] > positions[id(start)]
        if finished and row is not finished[0] and name != "goal_settled":
            assert positions[id(row)] < positions[id(finished[0])], "Goal activity after terminal event"
        if name == "goal_finished":
            continue
        assert row["epoch"] == epoch
        target = {"goal_observation": observations, "goal_plan": plans, "goal_settled": settlements}[name]
        key = row["queue_id"] if name == "goal_settled" else row["round"]
        assert key not in target, "Repeated goal round or settlement"
        target[key] = row
    assert set(observations) == set(range(1, len(calls) + 1)), "Model calls and observed rounds differ"
    assert set(plans) <= set(observations)
    by_id = {row["queue_id"]: row for row in queues}
    replayed = {row["queue_id"]: row for row in replay["queues"]}
    matched, evidence, outcomes, failed_actions = [], [], [], []
    attempted_rejected_actions = 0
    current, previous_rev, last_settled_rev = initial, None, None
    previous_position = positions[id(start)]
    previous_actions, previous_summary = 0, ""
    for round_number, record in enumerate(calls, 1):
        observation = observations[round_number]
        data = model_input(record, command)
        assert data["goal_id"] == goal_id and data["goal_turn"] == round_number
        assert data["context_epoch"] == epoch and data["context_rev"] == observation["rev"]
        assert data["state_brief"] == observation["brief"]
        assert data["state_brief"]["cube"] == current, "Next model input did not contain actual preceding effects"
        assert data.get("active_goal_objective") == command
        assert data.get("recent_step_outcomes", []) == outcomes, "Model feedback is not this goal's settled receipts"
        assert data.get("plan_summary", "") == previous_summary, "Model summary came from another round or goal"
        assert positions[id(observation)] > previous_position, "Model observed before previous queue settled"
        rev = observation["rev"]
        assert type(rev) is int and rev >= 0
        if previous_rev is not None:
            assert rev >= previous_rev and (not previous_actions or rev > previous_rev), "Stale observation revision"
        if last_settled_rev is not None:
            assert rev >= last_settled_rev
        plan_event = plans.get(round_number)
        queue_id = plan_event.get("queue_id") if plan_event else None
        queue = by_id.get(queue_id)
        answer = model_answer(record, [queue] if queue else [])
        answer.update(round=round_number, goal_id=goal_id, epoch=epoch, rev=rev, queue_id=queue_id)
        evidence.append(answer)
        previous_rev, previous_actions = rev, 0
        previous_position = positions[id(observation)]
        failed = answer["model_outcome"] in {"failed", "invalid_answer", "invalid_plan"}
        if failed:
            assert plan_event is None and round_number == len(calls), "Failed inference generated a plan or continued"
            continue
        if plan_event is None:
            assert terminal["status"] in {"error", "cancelled", "revoked", "stopped", "interrupted", "exhausted"}
            assert round_number == len(calls), "Unsubmitted model round was silently skipped"
            answer["not_submitted_reason"] = terminal.get("reason", terminal["status"])
            continue
        assert plan_event["rev"] == rev and positions[id(plan_event)] > previous_position
        assert plan_event["goal_status"] == answer["goal_status"] in {"continue", "completed", "blocked"}
        proposed = answer.get("proposed_moves", [])
        assert [step_move(step) for step in plan_event["steps"]] == proposed
        assert plan_event.get("plan_summary", "") == answer["plan_summary"]
        previous_summary = answer["plan_summary"]
        previous_position = positions[id(plan_event)]
        discarded = plan_event.get("discarded_reason")
        if queue is None:
            used_actions = sum(len(by_id[key]["queue"]["steps"]) for key in matched) + attempted_rejected_actions
            budget_invalid = len(proposed) > min(8, 96 - used_actions)
            if discarded == "context_changed":
                assert queue_id is None
                answer["not_submitted_reason"] = discarded
                continue
            if discarded == "action_budget" or budget_invalid:
                assert queue_id is None and budget_invalid
                answer["not_submitted_reason"] = "action_budget"
                continue
            if answer["goal_status"] == "blocked":
                assert queue_id is None
                answer["not_submitted_reason"] = "planner_blocked"
                continue
            if any(before == current and failed_move in proposed for before, failed_move in failed_actions):
                assert queue_id is None
                answer["not_submitted_reason"] = "repeated_failed_action"
                continue
            if terminal.get("reason") == "no_ready_capability":
                assert queue_id is None and round_number == len(calls) and terminal["status"] == "blocked"
                answer["not_submitted_reason"] = "no_ready_capability"
                continue
            if queue_id is not None:
                assert round_number == len(calls) and terminal["status"] in {"error", "blocked", "revoked", "exhausted", "stopped", "superseded"}
                rejection = terminal.get("reason")
                assert rejection in {
                    "resource_limit", "permission_denied", "unauthenticated", "revoked", "invalid_arguments",
                    "stale_context", "conflict", "not_found", "submission_fence", "goal_invalidated", "deadline",
                }, "Missing Hub queue lacks an explicit rejection or fence"
                if rejection not in {"submission_fence", "goal_invalidated", "deadline"}:
                    assert any(row.get("event") in {"error", "request_rejected"} for row in events)
                    attempted_rejected_actions += len(proposed)
                answer["not_submitted_reason"] = rejection
                continue
        if not proposed:
            assert queue_id is None, "Empty model plan acquired a queue"
            continue
        assert queue is not None, "Legal model actions were lost instead of submitted"
        assert len(proposed) <= 8 and discarded is None
        assert queue_id not in matched, "Multiple model rounds reused one queue"
        assert queue["queue"]["epoch"] == epoch and queue["queue"]["based_on_rev"] == rev
        assert replayed[queue_id]["before_world"] == current
        matched.append(queue_id)
        settlement = settlements[queue_id]
        assert settlement["round"] == round_number and settlement["state"] == queue["state"]
        assert receipt_facts(settlement["step_receipts"]) == receipt_facts(queue["step_receipts"])
        assert positions[id(settlement)] > previous_position and settlement["rev"] >= rev
        previous_position, last_settled_rev = positions[id(settlement)], settlement["rev"]
        previous_actions = replayed[queue_id]["executed_actions"]
        if previous_actions:
            assert settlement["rev"] > rev, "Actual effects did not advance the settled revision"
        current = replayed[queue_id]["after_world"]
        for receipt in queue["step_receipts"]:
            step = queue["queue"]["steps"][receipt["step_index"]]
            outcome = {"turn": round_number, "method_id": step["method_id"], "actor": step["actor"],
                       "args": step["args"], "state": receipt["state"]}
            outcome.update({key: receipt[key] for key in ("effect_summary", "failure_reason") if receipt.get(key)})
            outcomes.append(outcome)
            if receipt["state"] == "failed":
                failed_actions.append((replayed[queue_id]["before_world"], step_move(step)))
    assert matched == [row["queue_id"] for row in queues], "Hub queue was omitted or reordered in model evidence"
    assert set(settlements) == set(matched), "Unmatched goal settlement"
    if finished:
        assert terminal["rounds"] == len(calls)
        assert terminal["actions"] == len(replay["planned_moves"]) + attempted_rejected_actions <= 96
        assert isinstance(terminal["reason"], str)
        if terminal["status"] == "completion_claimed":
            assert evidence[-1]["goal_status"] == "completed" and not evidence[-1].get("proposed_moves")
            assert not evidence[-1].get("not_submitted_reason") and plans[len(calls)]["queue_id"] is None
    return {"model_outcome": "failed" if any(row["model_outcome"] in {
                "failed", "invalid_answer", "invalid_plan"} for row in evidence) else "verified",
            "goal_id": goal_id, "epoch": epoch, "goal_status": terminal["status"], "goal_finished": terminal,
            "rounds": evidence, "queue_ids": matched, "closed_loop_evidence": "passed"}


def classify_result(replay: dict, model: dict, wait_reason: str, errors: list[dict]) -> str:
    if model["model_outcome"] in {"failed", "invalid_answer", "invalid_plan"}:
        return "llm_failed"
    if wait_reason == "timeout":
        return "timeout"
    if "rounds" in model:
        if errors or wait_reason == "process_exit" or model["goal_status"] in {"error", "interrupted"}:
            return "agent_failed"
        if replay["solved"]:
            return "solved" if model["goal_status"] == "completion_claimed" and wait_reason == "goal_finished" else "solved_unverified"
        if model["goal_status"] == "exhausted":
            return "budget_exhausted"
        return "legal_unsolved"
    if model.get("goal_status") == "continue":
        return "unsupported_continue"
    if errors or wait_reason == "process_exit":
        return "agent_failed"
    if replay["solved"]:
        assert replay["queue_state"] == "completed" and model["model_outcome"] == "accepted"
        assert model.get("goal_status") == "completed"
        return "solved"
    return "legal_unsolved"
