"""Worker-only goal lifecycle tests with actual QueueBuilder validation and fake wire."""
import copy
import os
import sys
import threading
import unittest
from types import SimpleNamespace

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "src"))

from g2a_core.core_sdk import QueueBuilder
from g2a_core.desktop_goal_loop import DesktopGoalLoop
from g2a_core.schemas import (
    ActiveMethodGrant, CapabilityEntry, G2AError, PlanDecision,
    ProjectedContext, QueueReceipt, QueueStep, StepReceipt,
)


def context(rev=1, command=None, epoch=1):
    return ProjectedContext("slot", epoch, rev, "caps", {"counter": rev}, [
        ActiveMethodGrant("#42", "player", "ready"),
    ], command)


def plan(count=1, status="continue"):
    return PlanDecision("执行允许的动作", [QueueStep(i, "#42", "player", {}) for i in range(count)],
                        goal_status=status, plan_summary="根据当前观察推进")


class FakeController:
    def __init__(self):
        self.stop_requested = threading.Event()
        self.events, self.errors = [], []

    def emit(self, event, **payload):
        self.events.append(dict(event=event, **copy.deepcopy(payload)))

    def report_error(self, error):
        self.errors.append(error)


class FakeSDK:
    def __init__(self, decisions):
        self.closed = self.actions_paused = False
        self.session_id = "session"
        self.scope = SimpleNamespace(slot_id="slot", permitted_methods={"#42": ["player"]})
        self.capability_cache = {"caps": [CapabilityEntry("#42", "act", "", ["player"], {
            "type": "object", "properties": {}, "additionalProperties": False,
        })]}
        self.latest_context = None
        self._declined_queue_ids = {}
        self.planner = self
        self.decisions = list(decisions)
        self.calls, self.submits, self.queries, self.cancels, self.resumes = [], [], [], [], []
        self.pulls, self.pull_count = [], 0
        self.receipts = {}
        self.submit_state, self.submit_error = "completed", None
        self.on_plan = self.on_submit = None

    def plan(self, caps, ctx, memories, active_goal, recent_outcomes):
        self.calls.append((copy.deepcopy(ctx), copy.deepcopy(active_goal), copy.deepcopy(recent_outcomes), memories))
        if self.on_plan:
            self.on_plan()
        return self.decisions.pop(0)

    def build_queue(self, **kwargs):
        return QueueBuilder(self, **kwargs)

    def terminal(self, queue, state="completed"):
        steps = [StepReceipt(s.step_index, s.method_id, s.actor,
                             "succeeded" if state == "completed" else "cancelled") for s in queue.steps]
        return QueueReceipt(queue.queue_id, state, steps, context(queue.based_on_rev + 1, epoch=queue.epoch))

    def submit_queue_with_standard_recovery(self, queue, _submit_ctx):
        self.submits.append(copy.deepcopy(queue))
        if self.on_submit:
            self.on_submit(queue)
        if self.submit_error:
            raise self.submit_error
        receipt = self.terminal(queue) if self.submit_state == "completed" else QueueReceipt(queue.queue_id, self.submit_state, [])
        self.receipts[queue.queue_id] = receipt
        return None if self.submit_state == "awaiting_confirmation" else receipt

    def query_queue(self, queue_id):
        self.queries.append(queue_id)
        value = self.receipts[queue_id]
        if isinstance(value, Exception):
            raise value
        return value

    def cancel_queue(self, queue_id):
        self.cancels.append(queue_id)
        queue = next(q for q in self.submits if q.queue_id == queue_id)
        return self.terminal(queue, "cancelled")

    def resume_confirmed_queue(self, queue_id):
        self.resumes.append(queue_id)
        queue = next(q for q in self.submits if q.queue_id == queue_id)
        self.receipts[queue_id] = self.terminal(queue)
        return self.receipts[queue_id]

    def pull_context_if_due(self):
        self.pull_count += 1
        return self.pulls.pop(0) if self.pulls else None


class DesktopGoalLoopTests(unittest.TestCase):
    def make_loop(self, decisions, **kwargs):
        sdk, controller = FakeSDK(decisions), FakeController()
        loop = DesktopGoalLoop(sdk, controller, **kwargs)
        return loop, sdk, controller

    def start(self, loop):
        loop.accept_context(context(command="完成我的目标"))
        loop.tick()

    def test_sse_is_passive_and_no_push_multi_round_still_pulls(self):
        loop, sdk, ctl = self.make_loop([plan(), plan(), plan(0, "completed")])
        loop.accept_context(context())
        loop.tick()
        self.assertEqual(sdk.calls, [])
        loop.accept_context(context(command="完成我的目标"))
        self.assertEqual(sdk.calls, [])
        sdk.pulls = [None, context(2), context(3)]
        loop.tick()
        loop.tick()
        self.assertEqual(len(sdk.calls), 1)
        loop.tick()
        loop.tick()
        self.assertEqual(loop.state.status, "completion_claimed")
        self.assertEqual([q.supersedes for q in sdk.submits], [True, False])
        self.assertTrue(all(q.trigger == "player_command" for q in sdk.submits))
        self.assertEqual([call[1].turns_used for call in sdk.calls], [1, 2, 3])
        self.assertTrue(all(call[3] == [] for call in sdk.calls))
        self.assertEqual([len(call[2]) for call in sdk.calls], [0, 1, 2])
        plans = [e for e in ctl.events if e["event"] == "goal_plan"]
        self.assertIsInstance(plans[0]["steps"], list)
        self.assertIsNone(plans[-1]["queue_id"])
        self.assertEqual(ctl.events[-1]["actions"], 2)

    def test_action_completed_is_not_business_success_and_requires_fresh_pull(self):
        loop, sdk, _ = self.make_loop([plan(status="completed"), plan(0, "completed")])
        self.start(loop)
        self.assertEqual(loop.state.status, "in_progress")
        loop.accept_context(context(8))
        loop.tick()
        self.assertEqual(len(sdk.calls), 1)  # Push cannot bypass the mandatory pull.
        sdk.pulls = [context(5)]
        loop.tick()
        self.assertEqual(sdk.calls[-1][0].rev, 8)
        self.assertEqual(loop.state.status, "completion_claimed")

    def test_blocked_gets_exactly_one_generic_reflection(self):
        loop, sdk, _ = self.make_loop([plan(0, "blocked"), plan(0, "blocked")])
        self.start(loop)
        loop.tick()
        self.assertEqual(loop.state.status, "blocked")
        self.assertIn("primitive actions", sdk.calls[1][1].feedback)
        self.assertEqual(sdk.submits, [])

    def test_step_budget_replans_once_without_truncation(self):
        loop, sdk, _ = self.make_loop([plan(9), plan(9)])
        self.start(loop)
        loop.tick()
        self.assertEqual(loop.state.status, "exhausted")
        self.assertEqual(sdk.submits, [])
        loop, sdk, _ = self.make_loop([plan(2), plan(0, "completed")], max_actions=2)
        sdk.pulls = [context(2)]
        self.start(loop)
        loop.tick()
        self.assertEqual(loop.state.remaining_actions, 0)
        self.assertEqual(loop.state.status, "completion_claimed")

    def test_round_deadline_and_idle_budgets(self):
        loop, sdk, _ = self.make_loop([plan(0, "continue")], max_rounds=1)
        sdk.pulls = [context(2)]
        self.start(loop)
        loop.tick()
        self.assertEqual(loop.state.status, "exhausted")
        now = [0.0]
        loop, sdk, _ = self.make_loop([plan()], clock=lambda: now[0], timeout_sec=1)
        sdk.on_plan = lambda: now.__setitem__(0, 2)
        self.start(loop)
        self.assertEqual(loop.state.status, "exhausted")
        self.assertEqual(sdk.submits, [])
        loop, sdk, _ = self.make_loop([plan(0), plan(0)])
        sdk.pulls = [context(2)]
        self.start(loop)
        loop.tick()
        self.assertEqual(loop.state.status, "blocked")

    def test_duplicate_terminal_consumed_once(self):
        loop, sdk, ctl = self.make_loop([plan()])
        self.start(loop)
        batch = loop._queues[sdk.submits[0].queue_id]
        loop._consume(batch, sdk.receipts[batch.queue.queue_id])
        self.assertEqual(len(loop.state.recent_outcomes), 1)
        self.assertEqual(sum(e["event"] == "goal_settled" for e in ctl.events), 1)

    def test_new_command_cancels_old_identity_before_new_goal(self):
        loop, sdk, ctl = self.make_loop([plan(), plan(0, "completed")])
        sdk.submit_state = "running"
        self.start(loop)
        first = sdk.submits[0]
        loop.accept_context(context(2, "另一个目标"))
        loop.tick()
        self.assertEqual(sdk.cancels, [first.queue_id])
        self.assertEqual(len(sdk.calls), 1)
        loop.tick()
        self.assertEqual(sdk.calls[-1][1].objective, "另一个目标")
        self.assertEqual(sdk.calls[-1][2], [])
        self.assertEqual(sum(e["event"] == "goal_started" for e in ctl.events), 2)

    def test_late_plan_after_stop_new_command_or_epoch_never_submits(self):
        for change in ("stop", "command", "epoch"):
            with self.subTest(change=change):
                loop, sdk, _ = self.make_loop([plan()])
                sdk.on_plan = {
                    "stop": lambda: loop.stop(),
                    "command": lambda: loop.accept_context(context(2, "新目标")),
                    "epoch": lambda: loop.accept_context(context(1, epoch=2)),
                }[change]
                self.start(loop)
                self.assertEqual(sdk.submits, [])

    def test_late_submit_receipt_is_recorded_after_stop_without_new_work(self):
        loop, sdk, ctl = self.make_loop([plan(status="completed")])
        sdk.on_submit = lambda _queue: loop.stop()
        self.start(loop)
        self.assertEqual(loop.state.status, "stopped")
        self.assertEqual(len(loop.state.recent_outcomes), 1)
        self.assertEqual(sum(e["event"] == "goal_settled" for e in ctl.events), 1)
        loop.tick()
        self.assertEqual(len(sdk.calls), 1)

    def test_model_error_and_queue_failure_use_real_outcomes_without_memory(self):
        loop, sdk, ctl = self.make_loop([plan()])
        def fail():
            raise RuntimeError("model unavailable")
        sdk.on_plan = fail
        self.start(loop)
        self.assertEqual(loop.state.status, "error")
        self.assertEqual(len(ctl.errors), 1)
        self.assertEqual([e["event"] for e in ctl.events],
                         ["goal_started", "goal_observation", "goal_finished"])
        loop, sdk, _ = self.make_loop([plan(), plan(), plan()])
        sdk.submit_state = "running"
        self.start(loop)
        qid = sdk.submits[0].queue_id
        sdk.receipts[qid] = QueueReceipt(qid, "failed", [
            StepReceipt(0, "#42", "player", "failed", failure_reason="real_failure"),
        ])
        loop.tick()
        self.assertEqual(loop.state.status, "in_progress")
        self.assertEqual(loop.state.recent_outcomes[0].failure_reason, "real_failure")
        self.assertEqual(len(sdk.calls), 1)
        sdk.pulls = [context(1)]
        loop.tick()
        self.assertEqual(len(sdk.submits), 1)
        self.assertIn("整批未提交", loop.state.feedback)
        loop.tick()
        self.assertEqual(loop.state.status, "blocked")
        self.assertEqual(loop.state.last_failure_reason, "repeated_failed_action")

    def test_confirmation_after_superseding_command_is_cancelled_not_resumed(self):
        loop, sdk, _ = self.make_loop([plan()])
        sdk.submit_state = "awaiting_confirmation"
        self.start(loop)
        qid = sdk.submits[0].queue_id
        loop.confirm(qid)
        loop.accept_context(context(2, "替代旧目标"))
        loop.tick()
        self.assertEqual(sdk.resumes, [])
        self.assertEqual(sdk.cancels, [qid])

    def test_capability_revocation_cancels_current_batch(self):
        loop, sdk, _ = self.make_loop([plan()])
        sdk.submit_state = "running"
        self.start(loop)
        sdk.scope.permitted_methods = {"other": ["player"]}
        loop.tick()
        self.assertEqual(sdk.cancels, [sdk.submits[0].queue_id])
        self.assertEqual(loop.state.status, "cancelled")

    def test_no_ready_capability_allows_completion_observation_but_not_actions(self):
        for decision, expected in ((plan(), "blocked"), (plan(0, "completed"), "completion_claimed")):
            with self.subTest(expected=expected):
                loop, sdk, _ = self.make_loop([decision])
                observation = context(command="观察完成情况")
                observation.active_methods[0].readiness = "staged"
                loop.accept_context(observation)
                loop.tick()
                self.assertEqual(loop.state.status, expected)
                self.assertEqual(len(sdk.calls), 1)
                self.assertEqual(sdk.submits, [])

    def test_old_pull_waits_without_new_trustworthy_observation(self):
        loop, sdk, _ = self.make_loop([plan(), plan(0, "completed")])
        sdk.pulls = [context(1), context(2)]
        self.start(loop)
        loop.tick()
        self.assertEqual(len(sdk.calls), 1)
        loop.tick()
        self.assertEqual(loop.state.status, "completion_claimed")

    def test_changed_revision_discards_plan_and_uses_next_round(self):
        loop, sdk, _ = self.make_loop([plan(), plan(0, "completed")])
        sdk.on_plan = lambda: loop.accept_context(context(2))
        self.start(loop)
        sdk.on_plan = None
        loop.tick()
        self.assertEqual(sdk.submits, [])
        self.assertEqual(sdk.calls[-1][0].rev, 2)
        self.assertEqual(loop.state.turns_used, 2)

    def test_confirmation_only_resumes_original_identity_on_worker(self):
        loop, sdk, _ = self.make_loop([plan(), plan(0, "completed")])
        sdk.submit_state = "awaiting_confirmation"
        self.start(loop)
        qid = sdk.submits[0].queue_id
        loop.confirm(qid)
        loop.confirm(qid)
        self.assertEqual(sdk.resumes, [])
        loop.tick()
        self.assertEqual(sdk.resumes, [qid])
        self.assertEqual(len(sdk.submits), 1)
        self.assertEqual(loop.state.remaining_actions, 95)

    def test_decline_and_explicit_rejection_do_not_generate_replacement(self):
        loop, sdk, _ = self.make_loop([plan()])
        sdk.submit_state = "awaiting_confirmation"
        self.start(loop)
        qid = sdk.submits[0].queue_id
        sdk._declined_queue_ids[qid] = None
        loop.confirm(qid)
        loop.tick()
        self.assertEqual(sdk.resumes, [])
        self.assertIn(loop.state.status, ("cancelled", "blocked"))
        self.assertEqual(len(sdk.submits), 1)
        loop, sdk, ctl = self.make_loop([plan()])
        sdk.submit_error = G2AError("resource_limit", 429, "Limit")
        self.start(loop)
        loop.tick()
        self.assertEqual(len(sdk.submits), 1)
        self.assertEqual(loop.state.status, "blocked")
        self.assertFalse(ctl.errors)

    def test_unknown_only_queries_original_id_and_failure_halts(self):
        loop, sdk, _ = self.make_loop([plan()])
        sdk.submit_error = G2AError("outcome_unknown", 504, "Unknown")
        sdk.on_submit = lambda queue: sdk.receipts.__setitem__(
            queue.queue_id, G2AError("outcome_unknown", 504, "Still unknown"),
        )
        self.start(loop)
        qid = sdk.submits[0].queue_id
        loop.accept_context(context(2, "不要隐式重发"))
        loop.tick()
        self.assertEqual(sdk.queries, [qid])
        self.assertEqual(len(sdk.submits), 1)
        self.assertEqual(loop.state.status, "error")

    def test_submit_fence_checks_identity_scope_epoch_stop_and_deadline(self):
        loop, sdk, _ = self.make_loop([plan()])
        sdk.submit_state = "running"
        self.start(loop)
        payload = sdk.submits[0].to_dict()
        self.assertTrue(loop.may_submit(payload))
        tampered = copy.deepcopy(payload)
        tampered["steps"][0]["args"] = {"unexpected": True}
        self.assertFalse(loop.may_submit(tampered))
        sdk.scope.permitted_methods = {}
        self.assertFalse(loop.may_submit(payload))
        sdk.scope.permitted_methods = {"#42": ["player"]}
        sdk.latest_context = context(1, epoch=2)
        self.assertFalse(loop.may_submit(payload))
        sdk.latest_context = None
        loop.stop()
        self.assertFalse(loop.may_submit(payload))
        self.assertEqual(sdk.cancels, [])


if __name__ == "__main__":
    unittest.main()
