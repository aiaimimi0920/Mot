import unittest
from types import SimpleNamespace
from unittest.mock import patch

from test_sokoban_planner import LEVEL_A, capability, context, HeuristicReferencePlanner
from g2a_core import CoreSDK


class SokobanIntentTests(unittest.TestCase):
    def plan(self, text, rows=LEVEL_A, caps=None, **view):
        return HeuristicReferencePlanner().plan([capability()] if caps is None else caps, context(rows, text, **view), [])

    def test_hint_is_one_board_valid_step_without_queue_or_move_grant(self):
        for command in (
            "别替我推箱子，只给提示", "箱子下一步怎么推？", "just give me a hint", "don't solve Sokoban, just a hint",
        ):
            for rows, direction in (
                (["#####", "#@$.#", "#####"], "向右"), (["#####", "#.$@#", "#####"], "向左")
            ):
                with self.subTest(command=command, direction=direction):
                    result = self.plan(command, rows, caps=[])
                    self.assertFalse(result.planned_steps)
                    self.assertEqual(result.audience, "player_only")
                    self.assertIn(f"{direction}推", result.reply_text)
                    self.assertIn("不会替你操作", result.reply_text)

    def test_hint_distinguishes_walk_from_push_and_never_bluffs_when_blocked(self):
        walk = self.plan("给个提示", ["######", "#@ $.#", "######"])
        self.assertIn("向右走一格", walk.reply_text)
        self.assertFalse(walk.planned_steps)
        blocked = self.plan("给个提示", ["#####", "#$@.#", "#####"])
        self.assertIn("无法移出", blocked.reply_text)
        self.assertFalse(blocked.planned_steps)
        self.assertEqual(blocked.goal_status, "blocked")

    def test_stop_and_no_spoilers_override_executable_fragments(self):
        for command in (
            "不要替我解推箱子", "停止帮我推箱子", "等一下，先别推箱子", "不要提示，别帮我完成推箱子",
            "don't solve Sokoban", "no hints for this Sokoban", "skip for now", "no moves", "停",
        ):
            with self.subTest(command=command):
                result = self.plan(command)
                self.assertFalse(result.planned_steps)
                self.assertIn("不操作棋盘", result.reply_text)
                self.assertNotIn("向", result.reply_text)

    def test_ambiguous_request_never_becomes_a_full_board_solution(self):
        for command in (
            "SOKOBAN", "箱子", "移动箱子", "推箱", "把左上角的箱子往下推",
            "solve a different Sokoban puzzle", "推箱子有哪些规则",
        ):
            with self.subTest(command=command):
                result = self.plan(command)
                self.assertFalse(result.planned_steps)
                self.assertIsNotNone(result.reply_text)

    def test_direct_push_is_exactly_one_step_and_requires_adjacent_crate(self):
        rows = ["########", "# @$  .#", "########"]
        before = self.plan("往右推箱子", rows)
        self.assertEqual([step.args["direction"] for step in before.planned_steps], ["right"])
        self.assertIn("一步", before.reply_text)
        for command, board in (
            ("往左推箱子", rows),
            ("往右推箱子", ["########", "#@ $  .#", "########"]),
            ("往右推箱子", ["#######", "# @ $.#", "#######"]),
        ):
            with self.subTest(board=board):
                result = self.plan(command, board)
                self.assertFalse(result.planned_steps)
                self.assertIn("紧邻", result.reply_text)
        result = self.plan("往右推箱子", rows, caps=[])
        self.assertFalse(result.planned_steps)
        self.assertIn("能力", result.reply_text)
        result = self.plan("往右推箱子", rows, caps=[capability(directions=["left"])])
        self.assertFalse(result.planned_steps)
        self.assertIn("方向的移动授权", result.reply_text)
        for board, reason in (
            (["#######", "# @$$.#", "#   . #", "#######"], "被挡住"),
            (["######", "#   @#", "#   $#", "# .  #", "######"], "死角"),
        ):
            command = "往右推箱子" if reason == "被挡住" else "往下推箱子"
            result = self.plan(command, board)
            self.assertFalse(result.planned_steps)
            self.assertIn(reason, result.reply_text)

    def test_actual_sdk_routes_chat_without_queue_and_moves_once_when_requested(self):
        requests = []
        sdk = CoreSDK(planner=HeuristicReferencePlanner())
        sdk.session_id = "fixture"
        sdk.scope = SimpleNamespace(allow_chat=True, player_id="tester", game_instance_id="puzzle")
        sdk.capability_cache["digest"] = [capability()]
        rows = ["########", "# @$  .#", "########"]

        def receipt(operation, payload, **_):
            requests.append((operation, payload))

        def queue(q, **_):
            requests.append(("queue", [step.args for step in q.steps]))

        with patch.object(sdk, "_post_envelope", side_effect=receipt), patch.object(
            sdk, "submit_queue_with_standard_recovery", side_effect=queue,
        ):
            sdk.on_context_received(context(rows, "别替我推箱子，只给提示"))
            self.assertEqual([op for op, _ in requests], ["chat.send"])
            self.assertIn("下一步可向右推箱子", requests[0][1]["text"])
            requests.clear()
            sdk.on_context_received(context(rows, "往右推箱子"))
            after = context(["########", "#  @$ .#", "########"], None)
            after.rev += 1
            sdk.on_context_received(after)
            self.assertEqual([op for op, _ in requests], ["chat.send", "queue"])
            self.assertEqual(requests[1][1], [{"direction": "right"}])

    def test_explicit_completion_still_works_and_stop_does_not_inspect_invalid_board(self):
        for command in ("请帮我完成推箱子", "将所有箱子推到目标位置", "solve this level"):
            with self.subTest(command=command):
                self.assertGreater(len(self.plan(command).planned_steps), 1)
        stopped = self.plan("暂停", None)
        self.assertIn("不操作棋盘", stopped.reply_text)
        self.assertFalse(stopped.planned_steps)


if __name__ == "__main__":
    unittest.main()
