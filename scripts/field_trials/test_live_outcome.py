import unittest

from live import verify_outcome


class BridgeOutcomeTest(unittest.TestCase):
    def setUp(self):
        self.queues = [
            dict(queue="fix", state="completed", choice="固定索桥", applied_turn=1),
            dict(queue="cross", state="completed", choice="过桥", applied_turn=2),
        ]
        self.effects = [
            dict(execution_id="first", world=dict(id="01-01", turn=1, status="playing",
                 state={"岸位": 0, "索桥": 1, "绳": 0, "体力": 3})),
            dict(execution_id="second", world=dict(id="01-01", turn=2, status="won",
                 state={"岸位": 2, "索桥": 1, "绳": 0, "体力": 2})),
        ]
        self.final = [self.effects[1]["world"]]

    def verify(self):
        verify_outcome(self.queues, self.effects, self.final)

    def test_valid_two_turn_trace(self):
        self.verify()

    def test_rejects_duplicate_native_execution(self):
        self.effects[1]["execution_id"] = self.effects[0]["execution_id"]
        with self.assertRaisesRegex(AssertionError, "distinct Godot executions"):
            self.verify()

    def test_rejects_success_with_stale_ack(self):
        self.queues[1]["applied_turn"] = 1
        with self.assertRaisesRegex(AssertionError, "receipt does not confirm turn 2"):
            self.verify()

    def test_rejects_success_with_wrong_bank(self):
        self.effects[1]["world"]["state"]["岸位"] = 0
        with self.assertRaisesRegex(AssertionError, "Godot board does not confirm turn 2"):
            self.verify()

    def test_rejects_observer_disagreement(self):
        self.final = [dict(self.final[0], status="playing")]
        with self.assertRaisesRegex(AssertionError, "disagree"):
            self.verify()
