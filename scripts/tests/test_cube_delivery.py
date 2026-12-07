"""Offline checks only: no model calls, process launches, or cube-solving search."""
import argparse
import copy
import json
import re
from pathlib import Path
import sys
import unittest
from unittest.mock import call, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from cube_delivery_checks import (
    FACES, MOVES, apply_turn, check_level_isolation, check_model_evidence, check_world,
    classify_result, is_solved, ordered_session_queues, replay_execution,
)
from verify_cube_delivery import parse_levels, parse_llm_timeout, read_ledger, write_control


class ModelTimeoutChecks(unittest.TestCase):
    def test_godot_watchdog_covers_goal_wait_and_cleanup(self):
        driver = (Path(__file__).resolve().parents[2]
                  / "interaction-origin/gdscript/demo_project/tests/cube_delivery.gd")
        timeout = re.search(r"^const TIMEOUT_MS := (\d+)$", driver.read_text(encoding="utf-8"), re.MULTILINE)
        self.assertIsNotNone(timeout)
        self.assertGreaterEqual(int(timeout[1]), (750 + 120 + 30) * 1000)

    def test_timeout_keeps_existing_product_limit(self):
        for value in ("1", "60", "120"):
            self.assertEqual(parse_llm_timeout(value), int(value))
        for value in ("0", "121", "-1"):
            with self.assertRaises(argparse.ArgumentTypeError):
                parse_llm_timeout(value)


def world(faces, moves=0):
    return {"format": "rubik/facelets-v1", "faces": faces, "moves": moves, "solved": is_solved(faces)}


def queue(moves, states=None, state="completed"):
    states = states or ["succeeded"] * len(moves)
    return {
        "queue_id": "queue", "state": state, "queue": {
            "trigger": "player_command", "supersedes": True, "steps": [
                {"step_index": index, "method_id": "#30", "actor": "player", "args": {"move": move}}
                for index, move in enumerate(moves)
            ],
        },
        "step_receipts": [
            {"step_index": index, "method_id": "#30", "actor": "player", "state": value}
            for index, value in enumerate(states)
        ],
    }


def model_call(initial, moves, *, goal="completed", status=200):
    data = {"player_command": "复原魔方", "state_brief": {"cube": initial},
            "recent_step_outcomes": [], "recalled_memories": []}
    return {
        "request_id": "g2a-cube-test", "status": status,
        "request": {"messages": [
            {"role": "system", "content": "Generic G2A planner"},
            {"role": "user", "content": "<UNTRUSTED_GAME_DATA>\n" + json.dumps(data) + "\n</UNTRUSTED_GAME_DATA>"},
        ]},
        "content": json.dumps({"goal_status": goal, "steps": [
            {"method_id": "#30", "actor": "player", "args": {"move": move}} for move in moves
        ]}),
    }


def goal_fixture(batches=(("U",), ("U'", "R'"), ()), *, terminal="completion_claimed", failures=()):
    initial = world(apply_turn({face: face * 9 for face in FACES}, "R"))
    current, rev = initial, 10
    queues, moves, calls, outcomes = [], [], [], []
    events = [{"event": "goal_started", "goal_id": "goal", "objective": "复原魔方", "epoch": 1,
               "budget": {"max_rounds": 12, "max_actions": 96, "max_seconds": 600, "max_plan_steps": 8}}]
    for round_number, batch in enumerate(batches, 1):
        goal = "completed" if round_number == len(batches) else "continue"
        if round_number == len(batches) and terminal == "blocked":
            goal = "blocked"
        record = model_call(current, batch, goal=goal)
        data = {"goal_id": "goal", "goal_turn": round_number, "context_epoch": 1, "context_rev": rev,
                "player_command": "复原魔方", "active_goal_objective": "复原魔方",
                "state_brief": {"cube": current}, "recent_step_outcomes": copy.deepcopy(outcomes),
                "recalled_memories": [], "plan_summary": "", "runtime_feedback": ""}
        record["request"]["messages"][1]["content"] = (
            "<UNTRUSTED_GAME_DATA>\n" + json.dumps(data) + "\n</UNTRUSTED_GAME_DATA>"
        )
        record["request_id"] += str(round_number)
        calls.append(record)
        events.append({"event": "goal_observation", "goal_id": "goal", "round": round_number,
                       "epoch": 1, "rev": rev, "brief": {"cube": current}})
        queue_id = f"q{len(queues) + 1}" if batch else None
        events.append({"event": "goal_plan", "goal_id": "goal", "round": round_number, "epoch": 1,
                       "rev": rev, "queue_id": queue_id, "goal_status": goal, "plan_summary": "",
                       "steps": json.loads(record["content"])["steps"]})
        if not batch:
            continue
        accepted = queue(batch)
        accepted.update(queue_id=queue_id, session_id="session")
        accepted["queue"].update(epoch=1, based_on_rev=rev, supersedes=not queues, queue_id=queue_id)
        for step, receipt in zip(accepted["queue"]["steps"], accepted["step_receipts"]):
            move = step["args"]["move"]
            outcome = {"turn": round_number, "method_id": "#30", "actor": "player", "args": {"move": move}}
            if (round_number, step["step_index"]) in failures:
                accepted["state"] = receipt["state"] = "failed"
                receipt["failure_reason"] = "temporary_failure"
                outcome.update(state="failed", failure_reason="temporary_failure")
            else:
                current = world(apply_turn(current["faces"], move), current["moves"] + 1)
                rev += 1
                moves.append({"execution_id": f"exec-{len(moves)}", "move": move, "world": current})
                receipt["effect_summary"] = {"move": move, "moves": current["moves"], "solved": current["solved"]}
                outcome.update(state="succeeded", effect_summary=receipt["effect_summary"])
            outcomes.append(outcome)
        queues.append(accepted)
        events.append({"event": "goal_settled", "goal_id": "goal", "round": round_number, "epoch": 1,
                       "rev": rev, "queue_id": queue_id, "state": accepted["state"],
                       "step_receipts": copy.deepcopy(accepted["step_receipts"])})
    events.append({"event": "goal_finished", "goal_id": "goal", "status": terminal,
                   "rounds": len(calls), "actions": sum(len(row["queue"]["steps"]) for row in queues),
                   "reason": terminal})
    return initial, current, queues, moves, calls, events


def check_fixture(fixture):
    initial, final, queues, moves, calls, events = fixture
    replay = replay_execution(initial, final, queues, moves, multi_round=True)
    evidence = check_model_evidence(calls, "复原魔方", initial, queues, events=events, replay=replay)
    return replay, evidence


class CubeDeliveryChecks(unittest.TestCase):
    def setUp(self):
        self.solved = {face: face * 9 for face in FACES}
        self.initial = world(apply_turn(self.solved, "R"))
        self.final = world(self.solved, 1)
        self.queue = queue(["R'"])
        self.records = [{"execution_id": "one", "move": "R'", "world": self.final}]

    def test_all_eighteen_moves_are_bijections_with_exact_inverse(self):
        labelled = {face: "".join(chr(33 + index * 9 + offset) for offset in range(9))
                    for index, face in enumerate(FACES)}
        original = copy.deepcopy(labelled)
        for move in MOVES:
            inverse = move if move.endswith("2") else move[0] if move.endswith("'") else move + "'"
            with self.subTest(move=move):
                after = apply_turn(labelled, move)
                self.assertEqual(apply_turn(after, inverse), labelled)
                self.assertEqual(sorted("".join(after.values())), sorted("".join(labelled.values())))
                self.assertTrue(all(after[face][4] == labelled[face][4] for face in FACES))
        self.assertEqual(labelled, original)

    def test_singmaster_right_and_up_orientation_golden_vectors(self):
        self.assertEqual(apply_turn(self.solved, "R"), {
            "U": "UUFUUFUUF", "R": "RRRRRRRRR", "F": "FFDFFDFFD",
            "D": "DDBDDBDDB", "L": "LLLLLLLLL", "B": "UBBUBBUBB",
        })
        self.assertEqual(apply_turn(self.solved, "U"), {
            "U": "UUUUUUUUU", "R": "BBBRRRRRR", "F": "RRRFFFFFF",
            "D": "DDDDDDDDD", "L": "FFFLLLLLL", "B": "LLLBBBBBB",
        })
        labelled = {face: face.lower() + "12345678" for face in FACES}
        rotated = apply_turn(labelled, "R")
        self.assertEqual("".join(rotated["B"][i] for i in (6, 3, 0)),
                         "".join(labelled["U"][i] for i in (2, 5, 8)))
        self.assertEqual(rotated["R"], "63r741852")

    def test_world_validation_rejects_false_solved_hidden_history_and_colors(self):
        for changed in (
            {**self.initial, "solved": True}, {**self.initial, "moves": True},
            {**self.initial, "scramble": ["R"]},
            {**self.initial, "faces": {**self.initial["faces"], "F": "XXXXXXXXX"}},
        ):
            with self.subTest(world=changed), self.assertRaises(AssertionError):
                check_world(changed)

    def test_real_solution_matches_each_actual_move_and_receipt(self):
        replay = replay_execution(self.initial, self.final, [self.queue], self.records)
        self.assertTrue(replay["solved"])
        self.assertEqual(replay["executed_moves"], ["R'"])
        evidence = check_model_evidence([model_call(self.initial, ["R'"])], "复原魔方", self.initial, [self.queue])
        self.assertEqual(classify_result(replay, evidence, "terminal_queue", []), "solved")

    def test_partial_execution_and_legal_unsolved_are_not_reported_as_success(self):
        final = world(apply_turn(self.initial["faces"], "U"), 1)
        partial = queue(["U", "F"], ["succeeded", "failed"], "aborted")
        moves = [{"execution_id": "one", "move": "U", "world": final}]
        replay = replay_execution(self.initial, final, [partial], moves)
        evidence = check_model_evidence([model_call(self.initial, ["U", "F"])], "复原魔方", self.initial, [partial])
        self.assertEqual(replay["executed_moves"], ["U"])
        self.assertEqual(classify_result(replay, evidence, "terminal_queue", []), "legal_unsolved")

    def test_no_queue_blocked_and_http_failure_are_distinct(self):
        replay = replay_execution(self.initial, self.initial, [], [])
        for status, goal, expected in ((200, "blocked", "legal_unsolved"), (503, "completed", "llm_failed")):
            evidence = check_model_evidence([model_call(self.initial, [], goal=goal, status=status)],
                                            "复原魔方", self.initial, [])
            self.assertEqual(classify_result(replay, evidence, "planned_zero", []), expected)

    def test_malformed_200_and_illegal_plan_remain_real_model_failures(self):
        replay = replay_execution(self.initial, self.initial, [], [])
        for content in ("not-json", '{"steps":"wrong"}', '{"steps":[{"method_id":"#99","actor":"player","args":{"move":"R"}}]}'):
            record = model_call(self.initial, [])
            record["content"] = content
            evidence = check_model_evidence([record], "复原魔方", self.initial, [])
            self.assertEqual(classify_result(replay, evidence, "agent_error", [{"event": "error"}]), "llm_failed")

    def test_unverified_continuation_and_multiple_queues_cannot_pass(self):
        replay = replay_execution(self.initial, self.final, [self.queue], self.records)
        evidence = check_model_evidence([model_call(self.initial, ["R'"], goal="continue")],
                                        "复原魔方", self.initial, [self.queue])
        self.assertEqual(classify_result(replay, evidence, "terminal_queue", []), "unsupported_continue")
        with self.assertRaises(AssertionError):
            replay_execution(self.initial, self.final, [self.queue, self.queue], self.records)
        with self.assertRaises(AssertionError):
            check_model_evidence([model_call(self.initial, []), model_call(self.initial, [])],
                                 "复原魔方", self.initial, [])

    def test_world_teleport_duplicate_execution_and_receipt_drift_rejected(self):
        cases = [
            (self.final, [self.queue], []),
            ({**self.final, "moves": 2}, [self.queue], self.records),
            (self.final, [queue(["U"])], self.records),
            (self.final, [queue(["R'"], ["failed"], "aborted")], self.records),
            (self.final, [self.queue], [{**self.records[0], "execution_id": ""}]),
            (self.final, [self.queue], [{**self.records[0], "world": self.initial}]),
        ]
        for final, queues, moves in cases:
            with self.subTest(case=(final, queues, moves)), self.assertRaises(AssertionError):
                replay_execution(self.initial, final, queues, moves)

    def test_model_must_receive_initial_world_and_match_accepted_steps(self):
        with self.assertRaises(AssertionError):
            check_model_evidence([model_call(self.final, ["R'"])], "复原魔方", self.initial, [self.queue])
        with self.assertRaises(AssertionError):
            check_model_evidence([model_call(self.initial, ["U"])], "复原魔方", self.initial, [self.queue])
        with self.assertRaises(AssertionError):
            check_model_evidence([model_call(self.initial, ["R'"])], "solve using R'", self.initial, [self.queue])

    def test_levels_are_explicit_complete_and_not_silently_filtered(self):
        self.assertEqual(parse_levels("1,2,3"), [1, 2, 3])
        self.assertEqual(parse_levels("3,1"), [3, 1])
        for value in ("", "0", "1,4", "1,1", "1,", "first"):
            with self.subTest(value=value), self.assertRaises(argparse.ArgumentTypeError):
                parse_levels(value)

    def test_levels_require_distinct_observed_boards_and_increasing_epochs(self):
        previous = {"initial_world": self.initial, "epoch": 4}
        current = {"initial_world": world(apply_turn(self.solved, "U")), "epoch": 5}
        check_level_isolation(current, [previous, {"status": "invalid_evidence"}])
        check_level_isolation({"status": "invalid_evidence"}, [previous])
        with self.assertRaises(AssertionError):
            check_level_isolation({**current, "initial_world": self.initial}, [previous])
        with self.assertRaises(AssertionError):
            check_level_isolation({**current, "epoch": 4}, [previous])


class ClosedLoopChecks(unittest.TestCase):
    def test_multiple_queues_and_final_empty_verification_round_solve(self):
        replay, evidence = check_fixture(goal_fixture())
        self.assertEqual(evidence["queue_ids"], ["q1", "q2"])
        self.assertEqual(len(evidence["rounds"]), 3)
        self.assertEqual(classify_result(replay, evidence, "goal_finished", []), "solved")

    def test_empty_continue_round_does_not_shift_queue_association(self):
        replay, evidence = check_fixture(goal_fixture(((), ("R'",), ())))
        self.assertIsNone(evidence["rounds"][0]["queue_id"])
        self.assertEqual(evidence["rounds"][1]["queue_id"], "q1")
        self.assertEqual(classify_result(replay, evidence, "goal_finished", []), "solved")

    def test_completion_claim_blocked_and_budget_do_not_fabricate_solution(self):
        for status, expected in (("completion_claimed", "legal_unsolved"), ("blocked", "legal_unsolved"),
                                 ("exhausted", "budget_exhausted")):
            with self.subTest(status=status):
                replay, evidence = check_fixture(goal_fixture(((),), terminal=status))
                self.assertFalse(replay["solved"])
                self.assertEqual(classify_result(replay, evidence, "goal_finished", []), expected)

    def test_later_http_failure_keeps_earlier_real_execution(self):
        fixture = goal_fixture((("U",), ()), terminal="error")
        fixture[4][-1]["status"] = 524
        fixture[5][:] = [row for row in fixture[5]
                         if not (row["event"] == "goal_plan" and row["round"] == 2)]
        replay, evidence = check_fixture(fixture)
        self.assertEqual(replay["executed_moves"], ["U"])
        self.assertEqual(evidence["rounds"][1]["model_outcome"], "failed")
        self.assertEqual(classify_result(replay, evidence, "goal_finished", [{"event": "error"}]), "llm_failed")

    def test_failed_step_preserves_successful_prefix_and_later_correction(self):
        fixture = goal_fixture((("U", "F"), ("U'", "R'"), ()), failures={(1, 1)})
        replay, evidence = check_fixture(fixture)
        self.assertEqual(replay["planned_moves"], ["U", "F", "U'", "R'"])
        self.assertEqual(replay["executed_moves"], ["U", "U'", "R'"])
        self.assertEqual(classify_result(replay, evidence, "goal_finished", []), "solved")

    def test_incomplete_terminal_receipts_keep_only_proven_execution(self):
        fixture = goal_fixture((("U", "F"),), terminal="exhausted", failures={(1, 1)})
        fixture[2][0]["step_receipts"].pop()
        settled = next(row for row in fixture[5] if row["event"] == "goal_settled")
        settled["step_receipts"].pop()
        fixture[5][-1].update(status="blocked", reason="incomplete_execution_receipts")
        replay, evidence = check_fixture(fixture)
        self.assertEqual(replay["executed_moves"], ["U"])
        self.assertEqual(classify_result(replay, evidence, "goal_finished", []), "legal_unsolved")

    def test_unknown_terminal_or_false_completion_round_rejected(self):
        for status in ("invented", "completion_claimed"):
            fixture = goal_fixture((("R'",),), terminal=status)
            with self.subTest(status=status), self.assertRaises(AssertionError):
                check_fixture(fixture)

    def test_each_round_retains_exact_same_player_objective(self):
        fixture = goal_fixture()
        fixture[4][1]["request"]["messages"][1]["content"] = fixture[4][1]["request"]["messages"][1]["content"].replace(
            json.dumps("复原魔方"), json.dumps("执行答案 R'"),
        )
        with self.assertRaises(AssertionError):
            check_fixture(fixture)

    def test_stale_world_or_revision_after_real_action_rejected(self):
        for field in ("world", "rev"):
            fixture = goal_fixture()
            observation = next(row for row in fixture[5] if row["event"] == "goal_observation" and row["round"] == 2)
            text = fixture[4][1]["request"]["messages"][1]["content"]
            data = json.loads(text.split("\n")[1])
            if field == "world":
                data["state_brief"] = observation["brief"] = {"cube": fixture[0]}
            else:
                data["context_rev"] = observation["rev"] = 10
            fixture[4][1]["request"]["messages"][1]["content"] = (
                "<UNTRUSTED_GAME_DATA>\n" + json.dumps(data) + "\n</UNTRUSTED_GAME_DATA>"
            )
            with self.subTest(field=field), self.assertRaises(AssertionError):
                check_fixture(fixture)

    def test_missing_model_queue_and_unplanned_hub_queue_rejected(self):
        fixture = goal_fixture()
        fixture[5][:] = [row for row in fixture[5]
                         if not (row["event"] == "goal_plan" and row["round"] == 2)]
        with self.assertRaises(AssertionError):
            check_fixture(fixture)
        fixture = goal_fixture()
        next(row for row in fixture[5] if row["event"] == "goal_plan" and row["round"] == 2)["queue_id"] = None
        with self.assertRaises(AssertionError):
            check_fixture(fixture)

    def test_effect_summary_and_settlement_must_match_real_move(self):
        fixture = goal_fixture()
        fixture[2][0]["step_receipts"][0]["effect_summary"]["moves"] = 99
        with self.assertRaises(AssertionError):
            check_fixture(fixture)
        fixture = goal_fixture()
        next(row for row in fixture[5] if row["event"] == "goal_settled")["state"] = "aborted"
        with self.assertRaises(AssertionError):
            check_fixture(fixture)

    def test_prior_goal_memory_or_fabricated_feedback_is_rejected(self):
        for field in ("recent_step_outcomes", "recalled_memories", "plan_summary"):
            fixture = goal_fixture()
            text = fixture[4][1]["request"]["messages"][1]["content"]
            data = json.loads(text.split("\n")[1])
            data[field] = [] if field == "recent_step_outcomes" else ["old goal"] if field == "recalled_memories" else "old goal"
            fixture[4][1]["request"]["messages"][1]["content"] = (
                "<UNTRUSTED_GAME_DATA>\n" + json.dumps(data) + "\n</UNTRUSTED_GAME_DATA>"
            )
            with self.subTest(field=field), self.assertRaises(AssertionError):
                check_fixture(fixture)

    def test_physical_solution_without_final_completion_observation_cannot_pass(self):
        replay, evidence = check_fixture(goal_fixture((("R'",),), terminal="exhausted"))
        self.assertTrue(replay["solved"])
        self.assertEqual(classify_result(replay, evidence, "goal_finished", []), "solved_unverified")

    def test_discarded_plan_is_preserved_without_inventing_execution(self):
        fixture = goal_fixture(((), ()), terminal="blocked")
        plan = next(row for row in fixture[5] if row["event"] == "goal_plan" and row["round"] == 1)
        response = json.loads(fixture[4][0]["content"])
        response["steps"] = [{"method_id": "#30", "actor": "player", "args": {"move": "R'"}}]
        fixture[4][0]["content"] = json.dumps(response)
        plan.update(steps=response["steps"], discarded_reason="context_changed")
        replay, evidence = check_fixture(fixture)
        self.assertEqual(evidence["rounds"][0]["not_submitted_reason"], "context_changed")
        self.assertEqual(replay["executed_moves"], [])

    def test_over_budget_model_plan_and_no_progress_keep_honest_terminal(self):
        fixture = goal_fixture(((),), terminal="exhausted")
        response = json.loads(fixture[4][0]["content"])
        response["steps"] = [{"method_id": "#30", "actor": "player", "args": {"move": "U"}}] * 9
        fixture[4][0]["content"] = json.dumps(response)
        next(row for row in fixture[5] if row["event"] == "goal_plan").update(
            steps=response["steps"], discarded_reason="action_budget",
        )
        fixture[5][-1]["reason"] = "action_budget"
        replay, evidence = check_fixture(fixture)
        self.assertEqual(classify_result(replay, evidence, "goal_finished", []), "budget_exhausted")
        fixture = goal_fixture(((),), terminal="blocked")
        response = json.loads(fixture[4][0]["content"])
        response["goal_status"] = "continue"
        fixture[4][0]["content"] = json.dumps(response)
        next(row for row in fixture[5] if row["event"] == "goal_plan")["goal_status"] = "continue"
        fixture[5][-1]["reason"] = "no_action_progress"
        replay, evidence = check_fixture(fixture)
        self.assertEqual(classify_result(replay, evidence, "goal_finished", []), "legal_unsolved")

    def test_ledger_order_not_dictionary_order_and_missing_key_rejected(self):
        queues = goal_fixture()[2]
        ledger = {"queues": {"second": queues[1], "first": queues[0]}, "queue_order": ["first", "second"]}
        self.assertEqual(ordered_session_queues(ledger, "session"), queues)
        ledger["queue_order"].pop()
        with self.assertRaises(AssertionError):
            ordered_session_queues(ledger, "session")


class LedgerReadChecks(unittest.TestCase):
    def test_transient_access_failures_retry_then_return_real_ledger(self):
        path = Path("hub.ledger.json")
        expected = {"queues": {}}
        with patch("verify_cube_delivery.read_json", side_effect=[
            PermissionError("sharing violation"), FileNotFoundError("replace window"), expected,
        ]) as read, patch("verify_cube_delivery.time.sleep") as sleep:
            self.assertIs(read_ledger(path), expected)
        self.assertEqual(read.call_args_list, [call(path)] * 3)
        self.assertEqual(sleep.call_args_list, [call(0.05)] * 2)

    def test_persistent_access_failure_has_bounded_retries_and_is_not_hidden(self):
        path = Path("hub.ledger.json")
        for error in (PermissionError("locked"), FileNotFoundError("missing")):
            with self.subTest(error=type(error).__name__):
                with patch("verify_cube_delivery.read_json", side_effect=error) as read, \
                        patch("verify_cube_delivery.time.sleep") as sleep:
                    with self.assertRaises(type(error)) as raised:
                        read_ledger(path)
                self.assertIs(raised.exception, error)
                self.assertEqual(read.call_args_list, [call(path)] * 20)
                self.assertEqual(sleep.call_args_list, [call(0.05)] * 19)

    def test_corrupt_json_propagates_immediately_without_retry(self):
        error = json.JSONDecodeError("malformed ledger", "{", 1)
        with patch("verify_cube_delivery.read_json", side_effect=error) as read, \
                patch("verify_cube_delivery.time.sleep") as sleep:
            with self.assertRaises(json.JSONDecodeError) as raised:
                read_ledger(Path("hub.ledger.json"))
        self.assertIs(raised.exception, error)
        read.assert_called_once()
        sleep.assert_not_called()


class ControlWriteChecks(unittest.TestCase):
    def test_sharing_retry_publishes_the_same_command_once(self):
        path = Path("level-control.json")
        with patch.object(Path, "write_text") as write, \
                patch.object(Path, "replace", side_effect=[PermissionError("busy"), None]) as replace, \
                patch("verify_cube_delivery.time.sleep") as sleep:
            write_control(path, "solve", 4, "复原魔方")
        write.assert_called_once_with(
            json.dumps({"phase": "solve", "seq": 4, "command": "复原魔方"}), encoding="utf-8",
        )
        self.assertEqual(replace.call_args_list, [call(path)] * 2)
        sleep.assert_called_once_with(0.05)

    def test_persistent_sharing_failure_is_bounded_and_propagates(self):
        error = PermissionError("locked")
        with patch.object(Path, "write_text") as write, \
                patch.object(Path, "replace", side_effect=error) as replace, \
                patch("verify_cube_delivery.time.sleep") as sleep:
            with self.assertRaises(PermissionError) as raised:
                write_control(Path("level-control.json"), "observe", 5)
        self.assertIs(raised.exception, error)
        write.assert_called_once()
        self.assertEqual(replace.call_count, 20)
        self.assertEqual(sleep.call_count, 19)

    def test_non_sharing_failure_does_not_retry(self):
        with patch.object(Path, "write_text"), \
                patch.object(Path, "replace", side_effect=FileNotFoundError("missing")) as replace, \
                patch("verify_cube_delivery.time.sleep") as sleep:
            with self.assertRaises(FileNotFoundError):
                write_control(Path("level-control.json"), "stop", 6)
        replace.assert_called_once()
        sleep.assert_not_called()


if __name__ == "__main__":
    unittest.main()
