"""Single-worker, bounded desktop goals; SSE only deposits observations and signals."""
from __future__ import annotations

import copy
import threading
import time
import uuid
from dataclasses import asdict, dataclass

from .agent_runtime import ActionOutcomeRecord, AgentGoalState, AgentGoalTracker
from .desktop_goal_receipts import PENDING, validate_goal_receipt
from .schemas import G2AError, MethodCallQueue, ProjectedContext, QueueReceipt


@dataclass
class _Batch:
    queue: MethodCallQueue
    context: ProjectedContext
    generation: int
    goal_id: str
    round: int
    settled: bool = False
    cancel_requested: bool = False
    resumed: bool = False
    awaiting_confirmation: bool = False
    failure_reason: str | None = None
    retry_at: float = 0.0
    recovery_errors: int = 0


class DesktopGoalLoop:
    def __init__(
        self, sdk, controller, *, max_rounds=12, max_actions=96,
        timeout_sec=600, max_plan_steps=8, clock=time.monotonic,
    ):
        if any(type(value) is not int or value < 1 for value in (max_rounds, max_actions, max_plan_steps)):
            raise ValueError("Goal count budgets must be positive integers")
        if not isinstance(timeout_sec, (int, float)) or not 0 < timeout_sec <= 600:
            raise ValueError("Goal timeout must be in (0, 600]")
        self.sdk, self.controller, self.clock = sdk, controller, clock
        self.budget = dict(max_rounds=max_rounds, max_actions=max_actions,
                           max_seconds=timeout_sec, max_plan_steps=max_plan_steps)
        self.state: AgentGoalState | None = None
        self._lock, self._tick_lock = threading.RLock(), threading.Lock()
        self._generation = self._goal_generation = 0
        self._context = self._pending_command = None
        self._seen_commands = {}
        self._confirmed = set()
        self._queues: dict[str, _Batch] = {}
        self._inflight = None
        self._active = self._halted = False
        self._stopped = None
        self._deadline = 0.0
        self._actions = self._blocked = self._idle = self._invalid = self._repeated = 0
        self._needs_fresh = False
        self._goal_epoch = None
        self._session_id = None
        self._fresh_floor = None
        self._observation_serial = self._fresh_serial = 0
        self.last_rejection = None

    def _observe(self, context, *, command=False, replace_equal=True):
        if context is None:
            return
        with self._lock:
            if self.sdk.scope is not None and context.slot_id != self.sdk.scope.slot_id:
                return
            old = self._context
            if old is not None and (
                context.epoch < old.epoch
                or context.epoch == old.epoch and context.rev < old.rev
                or not replace_equal and context.epoch == old.epoch and context.rev == old.rev
            ):
                return
            if old is not None and (context.epoch != old.epoch or context.slot_id != old.slot_id):
                self._generation += 1
                self._pending_command = None
            self._context = copy.deepcopy(context)
            if command:
                self._observation_serial += 1
            text = (context.player_command or "").strip()
            key = (context.slot_id, context.epoch, context.rev, text)
            if command and text and key not in self._seen_commands and not self._stopped and not self._halted:
                self._seen_commands[key] = None
                if len(self._seen_commands) > 128:
                    self._seen_commands.pop(next(iter(self._seen_commands)))
                self._generation += 1
                self._pending_command = copy.deepcopy(context)

    def accept_context(self, context):
        """SSE-safe: no model, request, callback, or goal execution here."""
        self._observe(context, command=True)

    def confirm(self, queue_id):
        with self._lock:
            if queue_id in self._queues and not self._queues[queue_id].settled:
                self._confirmed.add(queue_id)

    def stop(self, reason="stopped"):
        """Invalidate late work without performing cancellation/network I/O."""
        with self._lock:
            if self._stopped is None:
                self._generation += 1
                self._stopped = reason
                self._pending_command = None
                self._finish("stopped", reason)

    def _live(self):
        return (
            self._active and not self._halted and not self._stopped
            and not self.controller.stop_requested.is_set()
            and not self.sdk.closed and not self.sdk.actions_paused
            and bool(self.sdk.session_id) and self.sdk.session_id == self._session_id
            and self.sdk.scope is not None and bool(self.sdk.scope.permitted_methods)
            and self._generation == self._goal_generation
            and self._context is not None and self._context.epoch == self._goal_epoch
            and self.sdk.scope.slot_id == self._context.slot_id
        )

    def may_submit(self, payload):
        """Last transport fence for both first submission and same-ID confirmation."""
        with self._lock:
            batch = self._queues.get(payload.get("queue_id"))
            if (
                batch is None or batch.settled or self._inflight != batch.queue.queue_id
                or not self._live() or batch.generation != self._generation
                or self.clock() >= self._deadline or payload != batch.queue.to_dict()
            ):
                return False
            context = self._context
            scope = self.sdk.scope
            latest = self.sdk.latest_context
            if (
                scope.slot_id != batch.context.slot_id
                or not self._same_snapshot(context, batch.context)
                or latest is not None and latest.slot_id != batch.context.slot_id
                or latest is not None and latest.epoch > batch.context.epoch
                or latest is not None and latest.epoch == batch.context.epoch
                and latest.rev >= batch.context.rev and not self._same_snapshot(latest, batch.context)
            ):
                return False
            grants = {(grant.method_id, grant.actor) for grant in context.active_methods}
            first = batch.queue.steps[0]
            grant = next((g for g in context.active_methods if (g.method_id, g.actor) == (
                first.method_id, first.actor,
            )), None)
            if grant is None or grant.readiness != "ready":
                return False
            target = first.args.get("target_id")
            if target is not None and grant.targets and not any(
                item.target_id == target and item.readiness == "ready" for item in grant.targets
            ):
                return False
            return all(
                step.actor in scope.permitted_methods.get(step.method_id, [])
                and (step.method_id, step.actor) in grants
                for step in batch.queue.steps
            )

    @staticmethod
    def _same_snapshot(left, right):
        return (left.slot_id, left.epoch, left.rev, left.capability_table_digest) == (
            right.slot_id, right.epoch, right.rev, right.capability_table_digest,
        )

    def _emit(self, event, **payload):
        state, context = self.state, self._context
        identity = dict(goal_id=state.goal_id, round=state.turns_used,
            epoch=context.epoch if context else self._goal_epoch,
            rev=context.rev if context else None)
        self.controller.emit(event, **(identity | payload))

    def _finish(self, status, reason):
        if not self._active:
            return
        self._active = False
        self.state.status = status
        self.state.last_failure_reason = reason if status != "completion_claimed" else None
        self._emit("goal_finished", status=status, rounds=self.state.turns_used,
                   actions=self._actions, reason=reason)

    def _start(self):
        with self._lock:
            context = self._pending_command
            if context is None or self._stopped or self._halted or self.controller.stop_requested.is_set():
                return
            self._pending_command = None
            self.state = AgentGoalState(
                goal_id=f"goal-{uuid.uuid4().hex[:12]}", objective=context.player_command.strip(),
                max_turns=self.budget["max_rounds"], max_plan_steps=self.budget["max_plan_steps"],
                remaining_actions=self.budget["max_actions"],
            )
            self._goal_generation, self._goal_epoch = self._generation, context.epoch
            self._session_id = self.sdk.session_id
            self._deadline = self.clock() + self.budget["max_seconds"]
            self._actions = self._blocked = self._idle = self._invalid = self._repeated = 0
            self._active, self._needs_fresh = True, False
            self._fresh_floor = None
            self._queues.clear()
            self._confirmed.clear()
            self._emit("goal_started", objective=self.state.objective, budget=dict(self.budget))

    def _budget_ok(self, *, model=False):
        if self.clock() >= self._deadline:
            self._finish("exhausted", "deadline")
            return False
        if model and self.state.turns_used >= self.budget["max_rounds"]:
            self._finish("exhausted", "model_round_budget")
            return False
        return True

    def tick(self):
        """Only the controller's worker calls this; concurrent/reentrant ticks do nothing."""
        if not self._tick_lock.acquire(blocking=False):
            return
        try:
            if self._stopped or self._halted:
                return
            self._observe(self.sdk.latest_context, replace_equal=False)
            if self.controller.stop_requested.is_set():
                self.stop()
            if self._stopped or self._halted:
                return
            if self._inflight is not None:
                self._poll()
                return
            if self._active and not self._live():
                self._finish("superseded" if self._pending_command else "revoked", "goal_invalidated")
            if self._pending_command is not None:
                if self.sdk.closed or self.sdk.actions_paused or self.sdk.scope is None:
                    return
                self._start()
            if not self._live() or not self._budget_ok():
                return
            if self._needs_fresh:
                fresh = self.sdk.pull_context_if_due()
                if fresh is None:
                    return
                self._observe(fresh, replace_equal=False)
                if not self._live() or not self._budget_ok():
                    return
                floor = self._fresh_floor or self._context
                pull_current = (
                    fresh.slot_id == floor.slot_id and fresh.epoch == floor.epoch
                    and fresh.rev >= floor.rev
                )
                trusted_push = (
                    self._observation_serial > self._fresh_serial
                    and self._context.epoch == floor.epoch and self._context.rev >= floor.rev
                )
                if not pull_current and not trusted_push:
                    return
                self._needs_fresh = False
            self._plan()
        except Exception as error:
            self._error(error)
        finally:
            self._tick_lock.release()

    def _error(self, error):
        if self._inflight is not None:
            self._halted = True  # Unknown outstanding identity must never be replaced.
            self._pending_command = None
        if isinstance(error, G2AError) and error.code == "resource_limit":
            self._rejection(error)
            self._finish("blocked", "resource_limit")
        else:
            self.controller.report_error(error)
            status = "revoked" if isinstance(error, G2AError) and error.code in (
                "revoked", "permission_denied", "unauthenticated",
            ) else "error"
            self._finish(status, error.code if isinstance(error, G2AError) else type(error).__name__)

    def _rejection(self, error):
        self.last_rejection = dict(code=error.code, http_status=error.http_status,
                                   retry_after_ms=error.retry_after_ms, cooldown_ms=error.cooldown_ms)
        self.controller.emit("request_rejected", **self.last_rejection,
                             message="请求被拒绝；目标已停止，仅核对原队列，不创建替代动作。")

    def _poll(self):
        batch = self._queues[self._inflight]
        if self.sdk.session_id != self._session_id:
            self._halted = True
            self._pending_command = None
            self._finish("revoked", "session_changed")
            return
        if self.clock() < batch.retry_at:
            return
        declined = batch.queue.queue_id in self.sdk._declined_queue_ids
        scope = self.sdk.scope
        grants = {(grant.method_id, grant.actor) for grant in self._context.active_methods}
        narrowed = scope is None or any(
            step.actor not in scope.permitted_methods.get(step.method_id, [])
            or (step.method_id, step.actor) not in grants for step in batch.queue.steps
        )
        stale_confirm = batch.awaiting_confirmation and not self.may_submit(batch.queue.to_dict())
        invalid = not self._live() or not self._budget_ok() or declined or narrowed or stale_confirm
        try:
            if (invalid or batch.failure_reason) and not batch.cancel_requested:
                batch.cancel_requested = True
                receipt = self.sdk.cancel_queue(batch.queue.queue_id)
            elif not invalid and batch.queue.queue_id in self._confirmed and not batch.resumed:
                self._confirmed.discard(batch.queue.queue_id)
                batch.resumed = True
                receipt = self.sdk.resume_confirmed_queue(batch.queue.queue_id)
            else:
                receipt = self.sdk.query_queue(batch.queue.queue_id)
        except G2AError as error:
            if error.code in ("resource_limit", "stale_context", "conflict"):
                batch.failure_reason = error.code
                self._rejection(error)
                self._finish("blocked", error.code)
                batch.recovery_errors += 1
                batch.retry_at = self.clock() + max(error.retry_after_ms or 0, error.cooldown_ms or 0) / 1000
                if batch.recovery_errors >= 3:
                    self._halted = True
                    self._pending_command = None
                return
            raise
        if receipt is not None:
            self._consume(batch, receipt)
        if declined:
            self._finish("blocked", "confirmation_declined")

    def validate_receipt(self, receipt: QueueReceipt) -> bool:
        """No effects: reject unknown/malformed facts; False withholds incomplete completion."""
        with self._lock:
            batch = self._queues.get(receipt.queue_id)
            if batch is None:
                raise G2AError("invalid_request", 400, "Receipt does not belong to a desktop goal queue")
            return not validate_goal_receipt(batch.queue, batch.context, receipt)

    def _consume(self, batch, receipt: QueueReceipt):
        incomplete = validate_goal_receipt(batch.queue, batch.context, receipt)
        if batch.settled:
            return
        latest = receipt.latest_context
        if latest is not None and not incomplete:
            self._observe(latest, replace_equal=False)
        if receipt.queue_state in PENDING:
            batch.awaiting_confirmation = receipt.queue_state == "awaiting_confirmation"
            return
        batch.settled = True
        self._inflight = None
        for step in receipt.step_receipts:
            if step.state not in ("pending", "executing"):
                self.state.recent_outcomes.append(ActionOutcomeRecord(
                    batch.round, receipt.queue_id, step.step_index, step.method_id, step.actor,
                    dict(batch.queue.steps[step.step_index].args), step.state,
                    step.effect_summary, step.failure_reason, batch.context.rev,
                ))
                if step.state == "failed":
                    self.state.failed_action_fingerprints.add(AgentGoalTracker.compute_action_state_fingerprint(
                        batch.context.state_brief, step.method_id, step.actor,
                        batch.queue.steps[step.step_index].args,
                    ))
        settled_context = receipt.latest_context or batch.context
        self._emit(
            "goal_settled", goal_id=batch.goal_id, round=batch.round,
            epoch=settled_context.epoch, rev=settled_context.rev, queue_id=receipt.queue_id,
            state=receipt.queue_state, step_receipts=[asdict(step) for step in receipt.step_receipts],
        )
        if not self._active:
            return
        if batch.generation != self._generation:
            self._finish("superseded" if self._pending_command else "revoked", "goal_invalidated")
        elif batch.failure_reason:
            self._finish("blocked", batch.failure_reason)
        elif incomplete:
            self._finish("blocked", "incomplete_execution_receipts")
        elif receipt.queue_state == "failed" and any(s.state == "failed" for s in receipt.step_receipts):
            self.state.feedback = "执行回执报告失败；请依据真实失败结果与新观察调整计划，不要重复相同状态下已失败动作。"
            self._await_observation()
        elif receipt.queue_state != "completed":
            self._finish("cancelled" if receipt.queue_state == "cancelled" else "blocked",
                         f"queue_{receipt.queue_state}")
        else:
            self._await_observation()

    def _await_observation(self):
        self.state.status = "in_progress"
        self._needs_fresh = True
        self._fresh_floor = copy.deepcopy(self._context)
        self._fresh_serial = self._observation_serial

    def _emit_plan(self, context, decision, queue_id=None, **extra):
        self._emit(
            "goal_plan", epoch=context.epoch, rev=context.rev, queue_id=queue_id, goal_status=decision.goal_status,
            steps=[step.to_dict() for step in decision.planned_steps],
            plan_summary=self.state.plan_summary, **extra,
        )

    def _plan(self):
        if not self._budget_ok(model=True):
            return
        with self._lock:
            if not self._live():
                return
            context = copy.deepcopy(self._context)
            generation = self._generation
            context.player_command = self.state.objective
            self.state.turns_used += 1
            self.state.status = "in_progress"
        self._emit("goal_observation", epoch=context.epoch, rev=context.rev, brief=copy.deepcopy(context.state_brief))
        caps = self.sdk.capability_cache.get(context.capability_table_digest, [])
        decision = self.sdk.planner.plan(
            caps, context, memories=[], active_goal=self.state, recent_outcomes=self.state.recent_outcomes,
        )
        self._observe(self.sdk.latest_context, replace_equal=False)
        if not self._live() or generation != self._generation:
            if self.controller.stop_requested.is_set():
                self.stop()
            elif self._active:
                self._finish("superseded" if self._pending_command else "revoked", "goal_invalidated")
            return
        if not self._budget_ok():
            return
        self.state.plan_summary = decision.plan_summary[:1000]
        current = self._context
        if (context.epoch, context.rev, context.capability_table_digest) != (
            current.epoch, current.rev, current.capability_table_digest,
        ):
            self.state.feedback = "观察在规划期间更新；请依据新的观察重新规划，不要沿用过期动作。"
            self._emit_plan(context, decision, discarded_reason="context_changed")
            return
        steps = decision.planned_steps
        invalid = len(steps) > min(self.state.max_plan_steps, self.state.remaining_actions)
        repeat = any(AgentGoalTracker.compute_action_state_fingerprint(
            context.state_brief, step.method_id, step.actor, step.args,
        ) in self.state.failed_action_fingerprints for step in steps)
        ready = any(
            grant.readiness == "ready"
            and grant.actor in self.sdk.scope.permitted_methods.get(grant.method_id, [])
            for grant in context.active_methods
        )
        queue = None
        if steps and not invalid and not repeat and ready and decision.goal_status != "blocked":
            builder = self.sdk.build_queue(
                context=context, intent_summary=decision.intent_summary or self.state.objective,
                trigger="player_command", supersedes=not self.state.submitted_queues,
            )
            for step in steps:
                builder.add_step(step.method_id, step.actor, step.args)
            queue = builder.build()
        self._emit_plan(context, decision, queue.queue_id if queue else None)
        if not ready and (steps or decision.goal_status != "completed"):
            self._finish("blocked", "no_ready_capability")
            return
        if repeat:
            self._repeated += 1
            self.state.feedback = "该计划包含在相同观察状态下已经失败的动作，整批未提交；请改变计划或报告受阻。"
            if self._repeated > 1:
                self._finish("blocked", "repeated_failed_action")
            return
        if invalid:
            self._invalid += 1
            self.state.feedback = (f"计划超出本轮 {self.state.max_plan_steps} 步或剩余 {self.state.remaining_actions} 步预算；"
                                   "请给出预算内的完整可执行批次，不要假定未提交动作已经执行。")
            if self._invalid > 1 or self.state.remaining_actions == 0:
                self._finish("exhausted", "action_budget")
            return
        if decision.goal_status == "blocked":
            self._blocked += 1
            if self._blocked > 1:
                self._finish("blocked", "planner_blocked")
            else:
                self.state.feedback = ("请重新检查已授权的 primitive actions 是否可以组合成实现目标的计划；"
                                       "缺少高层专用方法不代表目标不可达。仅依据真实观察与能力，不要虚构动作或结果。")
            return
        if queue is None:
            if decision.goal_status == "completed":
                self._finish("completion_claimed", "model_claim_without_business_verification")
            else:
                self._idle += 1
                if self._idle >= 2:
                    self._finish("blocked", "no_action_progress")
                else:
                    self.state.feedback = "上一轮没有可执行动作；请依据新观察推进目标或明确报告受阻。"
                    self._needs_fresh = True
            return
        if not self._budget_ok() or not self._live():
            return
        batch = _Batch(queue, context, generation, self.state.goal_id, self.state.turns_used)
        self._queues[queue.queue_id], self._inflight = batch, queue.queue_id
        if not self.may_submit(queue.to_dict()):
            self._inflight = None
            self._finish("revoked", "submission_fence")
            return
        self.state.submitted_queues.append(queue.queue_id)
        self._actions += len(steps)
        self.state.remaining_actions -= len(steps)
        self.state.status = "awaiting_execution"
        self._idle = 0
        try:
            receipt = self.sdk.submit_queue_with_standard_recovery(queue, _submit_ctx=context)
        except G2AError as error:
            if error.code == "outcome_unknown":
                receipt = self.sdk.query_queue(queue.queue_id)
            elif error.code in (
                "resource_limit", "revoked", "permission_denied", "unauthenticated",
                "invalid_arguments", "stale_context", "conflict", "not_found",
            ):
                self._inflight = None  # Explicit rejection did not accept a new action queue.
                if error.code == "conflict" and generation != self._generation:
                    self._finish("superseded" if self._pending_command else "revoked", "goal_invalidated")
                    return
                raise
            else:
                raise
        if receipt is not None:
            self._consume(batch, receipt)
        else:
            batch.awaiting_confirmation = True
        if self.controller.stop_requested.is_set():
            self.stop()
        if self._active:
            self._budget_ok()
