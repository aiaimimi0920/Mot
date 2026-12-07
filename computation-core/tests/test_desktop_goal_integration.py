"""Real desktop SDK recovery hooks exercised against a synchronous fake Hub wire."""
import copy
import os
import sys
import threading
import unittest
from types import SimpleNamespace

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "src"))

from g2a_core.desktop_agent_controller import DesktopCoreSDK
from g2a_core.schemas import (
    ActiveMethodGrant, CapabilityEntry, FrozenScope, G2AError, PlanDecision,
    ProjectedContext, QueueReceipt, QueueStep, StepReceipt,
)


def ctx(rev=1, command=None, *, slot="slot", epoch=1, digest="caps"):
    return ProjectedContext(slot, epoch, rev, digest, {"counter": rev}, [
        ActiveMethodGrant("#42", "player", "ready"),
    ], command)


class Controller:
    settings = SimpleNamespace(planner="llm")

    def __init__(self):
        self.stop_requested = threading.Event()
        self.events, self.errors = [], []

    def emit(self, event, **data):
        self.events.append(dict(event=event, **copy.deepcopy(data)))

    def report_error(self, error):
        self.errors.append(error)

    def stop(self):
        self.stop_requested.set()


class Planner:
    def __init__(self):
        self.calls = 0

    def plan(self, capabilities, context, memories, active_goal, recent_outcomes):
        self.calls += 1
        return PlanDecision("act", [QueueStep(0, "#42", "player", {})], goal_status="continue")


class DesktopGoalSDKIntegrationTests(unittest.TestCase):
    def make(self, *, early=False, reject_resume=None):
        controller, planner, wire = Controller(), Planner(), []
        sdk = DesktopCoreSDK(controller=controller, planner=planner)
        self.addCleanup(sdk._close_all_keepalive_conns)
        sdk.session_id = "session"
        sdk.scope = FrozenScope("player", "core", "game", "slot", "companion", "free",
                                {"#42": ["player"]}, "caps")
        sdk.capability_cache = {"caps": [CapabilityEntry("#42", "act", "", ["player"], {
            "type": "object", "properties": {}, "additionalProperties": False,
        })]}
        submitted = []

        def terminal(queue, state="completed"):
            return {
                "queue_id": queue["queue_id"], "queue_state": state,
                "step_receipts": [{
                    "step_index": 0, "method_id": "#42", "actor": "player",
                    "state": "succeeded" if state == "completed" else "cancelled",
                }],
            }

        def post(_endpoint, operation, payload, _token, _session):
            wire.append((operation, copy.deepcopy(payload)))
            if operation == "queue.submit":
                submitted.append(payload)
                if len(submitted) == 1:
                    if early:
                        sdk.on_event_queue_confirmed(payload["queue_id"])
                    raise G2AError("confirmation_required", 409, "Confirm")
                if reject_resume is not None:
                    raise reject_resume
                return terminal(payload)
            if operation == "queue.cancel":
                return terminal(submitted[0], "cancelled")
            if operation == "queue.query":
                return {"queue_id": payload["queue_id"], "queue_state": "awaiting_confirmation", "step_receipts": []}
            raise AssertionError(operation)

        sdk._custom_post_fn = post
        return sdk, controller, planner, wire

    def start(self, sdk):
        sdk.on_context_received(ctx(command="执行目标"))
        sdk.goal_loop.tick()

    def test_early_and_late_confirmation_never_resubmit_on_callback_thread(self):
        for early in (False, True):
            with self.subTest(early=early):
                sdk, ctl, planner, wire = self.make(early=early)
                self.start(sdk)
                qid = next(iter(sdk.pending_confirm_queues))
                self.assertEqual(len(wire), 1)
                if not early:
                    sdk.on_event_queue_confirmed(qid)
                self.assertEqual(len(wire), 1)
                sdk.goal_loop.tick()
                submits = [payload for operation, payload in wire if operation == "queue.submit"]
                self.assertEqual([item["queue_id"] for item in submits], [qid, qid])
                self.assertEqual(planner.calls, 1)
                self.assertEqual(len(sdk.goal_loop.state.recent_outcomes), 1)
                self.assertFalse(ctl.errors)

    def test_confirmation_stop_revision_and_session_change_fence(self):
        for change in ("stop", "rev", "digest", "session"):
            with self.subTest(change=change):
                sdk, ctl, _, wire = self.make()
                self.start(sdk)
                qid = next(iter(sdk.pending_confirm_queues))
                sdk.on_event_queue_confirmed(qid)
                if change == "stop":
                    sdk.goal_loop.stop()
                elif change == "session":
                    sdk.session_id = "replacement"
                else:
                    sdk.on_context_received(ctx(2 if change == "rev" else 1,
                                                digest="new" if change == "digest" else "caps"))
                with self.assertRaises(G2AError):
                    sdk.resume_confirmed_queue(qid)
                self.assertEqual(sum(operation == "queue.submit" for operation, _ in wire), 1)
                self.assertFalse(ctl.errors)

    def test_resume_429_retains_original_identity_for_terminal_cancellation(self):
        sdk, ctl, planner, wire = self.make(
            reject_resume=G2AError("resource_limit", 429, "Wait", retry_after_ms=500, cooldown_ms=900),
        )
        self.start(sdk)
        qid = next(iter(sdk.pending_confirm_queues))
        sdk.on_event_queue_confirmed(qid)
        sdk.goal_loop.tick()
        self.assertEqual(sdk.goal_loop.last_rejection["cooldown_ms"], 900)
        sdk.goal_loop._queues[qid].retry_at = 0
        sdk.goal_loop.tick()
        self.assertEqual(sdk.goal_loop.state.status, "blocked")
        self.assertEqual([payload["queue_id"] for _, payload in wire], [qid, qid, qid])
        self.assertEqual(wire[-1][0], "queue.cancel")
        self.assertEqual(planner.calls, 1)
        self.assertFalse(ctl.errors)

    def test_bad_receipt_cannot_pollute_context_or_outcomes(self):
        sdk, _, _, _ = self.make()
        self.start(sdk)
        loop = sdk.goal_loop
        batch = loop._queues[loop._inflight]
        for receipt in (
            QueueReceipt("other", "completed", [], ctx(100)),
            QueueReceipt(batch.queue.queue_id, "completed", [
                StepReceipt(0, "#OTHER", "player", "succeeded"),
            ], ctx(100)),
            QueueReceipt(batch.queue.queue_id, "completed", [
                StepReceipt(0, "#42", "player", "executing"),
            ], ctx(100)),
            QueueReceipt(batch.queue.queue_id, "completed", [
                StepReceipt(0, "#42", "player", "succeeded"),
            ], ctx(100, slot="other")),
        ):
            with self.subTest(receipt=receipt), self.assertRaises(G2AError):
                loop._consume(batch, receipt)
            self.assertEqual(loop._context.rev, 1)
            self.assertEqual(loop.state.recent_outcomes, [])

    def test_receipt_same_revision_does_not_overwrite_push_digest(self):
        sdk, _, _, _ = self.make()
        self.start(sdk)
        loop = sdk.goal_loop
        batch = loop._queues[loop._inflight]
        loop.accept_context(ctx(2, digest="updated"))
        loop._consume(batch, QueueReceipt(batch.queue.queue_id, "completed", [
            StepReceipt(0, "#42", "player", "succeeded"),
        ], ctx(2)))
        self.assertEqual(loop._context.capability_table_digest, "updated")

    def test_real_sdk_blocks_bad_and_incomplete_receipts_before_state_or_callback(self):
        sdk, _, _, _ = self.make()
        self.start(sdk)
        loop = sdk.goal_loop
        queue_id = loop._inflight
        original = sdk.latest_context = ctx()
        callbacks = []
        sdk.on_receipt_callback = callbacks.append
        for steps, slot, raises in (
            ([{"step_index": 0, "method_id": "#wrong", "actor": "player", "state": "succeeded"}], "slot", True),
            ([{"step_index": 0, "method_id": "#42", "actor": "player", "state": "executing"}], "slot", True),
            ([{"step_index": 0, "method_id": "#42", "actor": "player", "state": "succeeded"}], "other", True),
            ([], "slot", False),
        ):
            with self.subTest(steps=steps, slot=slot):
                payload = {
                    "queue_id": queue_id, "queue_state": "completed", "step_receipts": steps,
                    "latest_context": {
                        "slot_id": slot, "epoch": 1, "rev": 100, "capability_table_digest": "caps",
                        "state_brief": {"untrusted": "must not publish"}, "active_methods": [],
                    },
                }
                sdk._custom_post_fn = lambda *_args: payload
                if raises:
                    with self.assertRaises(G2AError):
                        sdk.query_queue(queue_id)
                else:
                    receipt = sdk.query_queue(queue_id)
                    self.assertFalse(loop.validate_receipt(receipt))
                self.assertIs(sdk.latest_context, original)
                self.assertEqual(callbacks, [])
                self.assertEqual(sdk.completed_receipts, [])
                self.assertEqual(loop._context.rev, 1)

    def test_real_sdk_aborted_steps_are_valid_terminal_facts(self):
        sdk, _, _, _ = self.make()
        self.start(sdk)
        loop = sdk.goal_loop
        batch = loop._queues[loop._inflight]
        callbacks = []
        sdk.on_receipt_callback = callbacks.append
        sdk._custom_post_fn = lambda *_args: {
            "queue_id": batch.queue.queue_id, "queue_state": "aborted",
            "step_receipts": [{
                "step_index": 0, "method_id": "#42", "actor": "player",
                "state": "aborted", "failure_reason": "origin_cancelled",
            }],
        }
        receipt = sdk.query_queue(batch.queue.queue_id)
        loop._consume(batch, receipt)
        self.assertEqual(callbacks, [receipt])
        self.assertEqual(loop.state.recent_outcomes[0].state, "aborted")
        self.assertEqual(loop.state.status, "blocked")
        self.assertIsNone(loop._inflight)


if __name__ == "__main__":
    unittest.main()
