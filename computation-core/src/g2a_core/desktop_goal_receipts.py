"""Pure validation of a desktop goal's original queue and returned execution facts."""
from .schemas import G2AError, MethodCallQueue, ProjectedContext, QueueReceipt

TERMINAL = frozenset(("completed", "failed", "cancelled", "declined", "rejected", "expired", "aborted"))
PENDING = frozenset(("pending", "accepted", "running", "executing", "awaiting_confirmation"))
STEP_STATES = frozenset(("pending", "executing", "succeeded", "failed", "cancelled", "aborted", "unknown"))


def validate_goal_receipt(
    queue: MethodCallQueue, context: ProjectedContext, receipt: QueueReceipt,
) -> bool:
    """Raise for malformed facts; return whether a completed receipt is incomplete."""
    if receipt.queue_id != queue.queue_id:
        raise G2AError("invalid_request", 400, "Goal receipt queue identity mismatch")
    if receipt.queue_state not in TERMINAL | PENDING:
        raise G2AError("outcome_unknown", 504, "Goal queue has unknown state")
    indexes = set()
    for step in receipt.step_receipts:
        if (
            type(step.step_index) is not int or step.step_index in indexes
            or not 0 <= step.step_index < len(queue.steps) or step.state not in STEP_STATES
            or receipt.queue_state in TERMINAL and step.state in ("pending", "executing")
        ):
            raise G2AError("invalid_request", 400, "Goal receipt step identity mismatch")
        indexes.add(step.step_index)
        expected = queue.steps[step.step_index]
        if (step.method_id, step.actor) != (expected.method_id, expected.actor):
            raise G2AError("invalid_request", 400, "Goal receipt capability identity mismatch")
    latest = receipt.latest_context
    if latest is not None and (latest.slot_id != context.slot_id or latest.epoch < context.epoch):
        raise G2AError("invalid_request", 400, "Goal receipt context identity mismatch")
    return receipt.queue_state == "completed" and (
        len(indexes) != len(queue.steps) or any(step.state != "succeeded" for step in receipt.step_receipts)
    )
