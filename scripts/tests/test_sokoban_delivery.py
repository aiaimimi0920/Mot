"""The release checker must reject a claimed victory unsupported by actual actions."""
import copy
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from sokoban_delivery_checks import check_move_records, replay_queue


class SokobanDeliveryChecks(unittest.TestCase):
    def setUp(self):
        self.initial = {"board": ["######", "#@$. #", "######"], "moves": 0, "pushes": 0, "won": False}
        self.final = {"board": ["######", "# @* #", "######"], "moves": 1, "pushes": 1, "won": True}
        self.queue = {
            "state": "completed", "queue": {"trigger": "player_command", "steps": [
                {"step_index": 0, "method_id": "#20", "actor": "player", "args": {"direction": "right"}},
            ]}, "step_receipts": [{"step_index": 0, "method_id": "#20", "actor": "player", "state": "succeeded"}],
        }

    def test_real_solution_and_matching_world(self):
        self.assertEqual(replay_queue(self.initial, self.final, self.queue), ["right"])

    def test_world_change_cannot_replace_execution(self):
        for field, value in (("board", self.initial["board"]), ("moves", 99), ("pushes", 0), ("won", False)):
            with self.subTest(field=field), self.assertRaises(AssertionError):
                replay_queue(self.initial, {**self.final, field: value}, self.queue)

    def test_wall_push_and_failed_receipt_are_rejected(self):
        for field, value in (("direction", "left"), ("state", "failed")):
            altered = copy.deepcopy(self.queue)
            if field == "direction":
                altered["queue"]["steps"][0]["args"][field] = value
            else:
                altered["step_receipts"][0][field] = value
            with self.subTest(field=field), self.assertRaises(AssertionError):
                replay_queue(self.initial, self.final, altered)

    def test_duplicate_steps_cannot_fake_single_move(self):
        altered = copy.deepcopy(self.queue)
        altered["queue"]["steps"] *= 2
        altered["step_receipts"] *= 2
        with self.assertRaises(AssertionError):
            replay_queue(self.initial, self.final, altered)

    def test_actual_moves_must_match_queue_and_world(self):
        move = {"execution_id": "step-1", "direction": "right", "world": self.final}
        check_move_records([move], ["right"], self.final)
        for moves in ([], [move, move], [{**move, "direction": "left"}],
                      [{**move, "world": self.initial}]):
            with self.subTest(moves=moves), self.assertRaises(AssertionError):
                check_move_records(moves, ["right"], self.final)


if __name__ == "__main__":
    unittest.main()
