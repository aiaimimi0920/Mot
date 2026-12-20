import os
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "src"))

from g2a_core.cli import HeuristicReferencePlanner
from g2a_core.schemas import ActiveMethodGrant, CapabilityEntry, ProjectedContext, TargetCandidate
from g2a_core.sokoban_planner import MAX_PLAN_STEPS, plan_sokoban


LEVEL_A = ["########", "#  . . #", "#  $ $ #", "#      #", "#  @   #", "########"]
LEVEL_B = ["########", "#      #", "# .$   #", "#   $ .#", "# @    #", "########"]
DELTAS = {"up": (0, -1), "right": (1, 0), "down": (0, 1), "left": (-1, 0)}


def capability(method_id="#20", directions=None):
    return CapabilityEntry(
        method_id, "sokoban_move", "Move one grid cell", ["player"],
        {
            "type": "object", "required": ["direction"], "additionalProperties": False,
            "properties": {"direction": {"type": "string", "enum": list(directions or DELTAS)}},
        },
    )


def context(board, command="请帮我完成推箱子", *, method_id="#20", won=False):
    return ProjectedContext(
        "slot-puzzle", 1, 1, "digest",
        {"sokoban": {"format": "sokoban/ascii-v1", "board": board, "moves": 0, "pushes": 0, "won": won}},
        [ActiveMethodGrant(method_id, "player", "ready")], player_command=command,
    )


def replay_moves(test, rows, steps):
    """Independent grid simulator verifies every generated move and final world."""
    walls, boxes, goals = set(), set(), set()
    player = None
    for y, row in enumerate(rows):
        for x, symbol in enumerate(row):
            if symbol == "#":
                walls.add((x, y))
            if symbol in "$*":
                boxes.add((x, y))
            if symbol in ".+*":
                goals.add((x, y))
            if symbol in "@+":
                player = (x, y)
    for index, step in enumerate(steps):
        test.assertEqual(step.step_index, index)
        test.assertEqual(step.actor, "player")
        dx, dy = DELTAS[step.args["direction"]]
        target = (player[0] + dx, player[1] + dy)
        test.assertTrue(0 <= target[0] < len(rows[0]) and 0 <= target[1] < len(rows))
        test.assertNotIn(target, walls)
        if target in boxes:
            destination = (target[0] + dx, target[1] + dy)
            test.assertTrue(0 <= destination[0] < len(rows[0]) and 0 <= destination[1] < len(rows))
            test.assertNotIn(destination, walls)
            test.assertNotIn(destination, boxes)
            boxes.remove(target)
            boxes.add(destination)
        player = target
    test.assertEqual(boxes, goals)


class SokobanPlannerTests(unittest.TestCase):
    def test_both_levels_have_complete_replayable_paths(self):
        for board in (LEVEL_A, LEVEL_B):
            with self.subTest(board=board):
                decision = HeuristicReferencePlanner().plan([capability()], context(board), [])
                self.assertTrue(decision.planned_steps, decision.reply_text)
                self.assertLessEqual(len(decision.planned_steps), MAX_PLAN_STEPS)
                self.assertEqual(decision.goal_status, "completed")
                replay_moves(self, board, decision.planned_steps)
                again = plan_sokoban([capability()], context(board))
                self.assertEqual(decision.planned_steps, again.planned_steps)

    def test_changed_board_and_real_method_id_not_hardcoded_answer(self):
        boards = (
            ["#####", "#@$.#", "#####"],
            ["#####", "#.$@#", "#####"],
            ["#####", "# . #", "# $ #", "# @ #", "#####"],
            ["#####", "# @ #", "# $ #", "# . #", "#####"],
        )
        for board, direction in zip(boards, ("right", "left", "up", "down")):
            with self.subTest(direction=direction):
                decision = plan_sokoban([capability("#73")], context(board, method_id="#73"))
                self.assertEqual(len(decision.planned_steps), 1)
                self.assertEqual(decision.planned_steps[0].method_id, "#73")
                self.assertEqual(decision.planned_steps[0].args, {"direction": direction})
                replay_moves(self, board, decision.planned_steps)

    def test_no_command_or_unrelated_command_never_executes(self):
        for command in (None, "", "hello", "看一下时间"):
            with self.subTest(command=command):
                decision = plan_sokoban([capability()], context(LEVEL_A, command))
                self.assertFalse(decision.planned_steps)
                self.assertIsNone(decision.reply_text)
        for command in ("solve", "solve Sokoban", "将所有箱子推到目标位置", "请帮我完成推箱子"):
            with self.subTest(command=command):
                self.assertTrue(plan_sokoban([capability()], context(LEVEL_A, command)).planned_steps)

    def test_deadlock_and_box_collision_cannot_make_fake_solution(self):
        for board in (
            ["#####", "#$@.#", "#####"],
            ["######", "#@$$.#", "#   .#", "######"],
        ):
            with self.subTest(board=board):
                decision = plan_sokoban([capability()], context(board))
                self.assertEqual(decision.goal_status, "blocked")
                self.assertFalse(decision.planned_steps)
                self.assertTrue(decision.reply_text)

    def test_invalid_external_boards_are_blocked(self):
        invalid = (
            None, [], ["#####", "#@$."], ["####", "#@@#", "#$*#", "####"],
            ["#####", "#@x.#", "#####"], ["#####", "#@$$#", "# . #", "#####"],
            ["x" * 17], [123], ["@"], [""],
        )
        for board in invalid:
            with self.subTest(board=board):
                decision = plan_sokoban([capability()], context(board))
                self.assertEqual(decision.goal_status, "blocked")
                self.assertFalse(decision.planned_steps)
        for key, value in (("format", "other"), ("moves", True), ("pushes", -1), ("won", "false")):
            ctx = context(LEVEL_A)
            ctx.state_brief["sokoban"][key] = value
            self.assertEqual(plan_sokoban([capability()], ctx).goal_status, "blocked")

    def test_permission_and_direction_contract_are_required(self):
        for mutation in ("no_cap", "no_grant", "staged", "actor", "deny", "bad_enum", "extra_required"):
            with self.subTest(mutation=mutation):
                caps, ctx = [capability()], context(LEVEL_A)
                if mutation == "no_cap":
                    caps = []
                elif mutation == "no_grant":
                    ctx.active_methods = []
                elif mutation == "staged":
                    ctx.active_methods[0].readiness = "staged"
                elif mutation == "actor":
                    caps[0].permitted_actors = ["companion"]
                elif mutation == "deny":
                    caps[0].default_policy = "deny"
                elif mutation == "bad_enum":
                    caps[0].params_schema["properties"]["direction"]["enum"] = ["teleport"]
                else:
                    caps[0].params_schema["required"].append("target_id")
                result = plan_sokoban(caps, ctx)
                self.assertEqual(result.goal_status, "blocked")
                self.assertFalse(result.planned_steps)

    def test_already_won_has_no_actions_and_inconsistent_flag_is_blocked(self):
        board = ["#####", "#@ *#", "#####"]
        result = plan_sokoban([capability()], context(board, won=True))
        self.assertFalse(result.planned_steps)
        self.assertIn("已经完成", result.reply_text)
        self.assertEqual(plan_sokoban([capability()], context(LEVEL_A, won=True)).goal_status, "blocked")

    def test_search_and_step_budgets_never_return_partial_paths(self):
        with patch("g2a_core.sokoban_planner.MAX_SEARCH_STATES", 1):
            limited = plan_sokoban([capability()], context(LEVEL_A))
        self.assertEqual(limited.goal_status, "blocked")
        self.assertFalse(limited.planned_steps)
        self.assertIn("预算", limited.reply_text)
        with patch("g2a_core.sokoban_planner.MAX_PLAN_STEPS", 1):
            limited = plan_sokoban([capability()], context(LEVEL_A))
        self.assertEqual(limited.goal_status, "blocked")
        self.assertFalse(limited.planned_steps)
        self.assertIn("不会截断", limited.reply_text)

    def test_legacy_workshop_still_dispatches_and_sokoban_never_falls_through(self):
        grants = [
            ActiveMethodGrant("#05", "player", "ready"),
            ActiveMethodGrant("#06", "player", "staged", [
                TargetCandidate("Bench_1", "Bench", "staged", alert_tag="halted_no_material"),
            ]),
        ]
        legacy = ProjectedContext("slot", 1, 1, "digest", {}, grants)
        result = HeuristicReferencePlanner().plan([], legacy, [])
        self.assertEqual([step.method_id for step in result.planned_steps], ["#05", "#06"])
        legacy.state_brief["sokoban"] = None
        legacy.player_command = "请帮我完成推箱子"
        result = HeuristicReferencePlanner().plan([], legacy, [])
        self.assertEqual(result.goal_status, "blocked")
        self.assertFalse(result.planned_steps)


if __name__ == "__main__":
    unittest.main()
