package hub

import (
	"fmt"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

// Atomic rollback retains the step outcomes recorded before the final commit.
// Only a complete set of observed successes is eligible for ledger-only reconciliation.
func completionPending(r *store.QueueLedgerRecord) bool {
	if r.State != "running" || r.CurrentExecutionID != nil || len(r.StepReceipts) == 0 || len(r.StepReceipts) != len(r.Queue.Steps) {
		return false
	}
	for _, step := range r.StepReceipts {
		if step.State != "succeeded" {
			return false
		}
	}
	return true
}

func completionUnknown(queueID string) *model.G2AError {
	return model.NewError(model.ErrOutcomeUnknown, 504, fmt.Sprintf("Completion not confirmed on disk; use queue.query for original queue_id %q, do not resubmit", queueID))
}

func (e *Engine) reconcileCompletedQueue(callerCoreID, sessionID, queueID string) (model.QueueReceipt, *model.G2AError) {
	receipt, err := store.Atomic(e.persistence, func(d *store.HubStoreData) (model.QueueReceipt, *model.G2AError) {
		sess, err := d.GetSessionForCaller(sessionID, callerCoreID)
		if err != nil {
			return model.QueueReceipt{}, err
		}
		rec := d.Queues[store.QueueKey(sessionID, queueID)]
		if rec == nil {
			return model.QueueReceipt{}, model.NewError(model.ErrNotFound, 404, "Unknown queue_id")
		}
		// Recheck under the write lock: another query or cancellation may have won.
		if completionPending(rec) {
			rec.State = "completed"
			if sess.ActiveQueueID != nil && *sess.ActiveQueueID == queueID {
				sess.ActiveQueueID = nil
			}
			sess.LastContextPushMs = e.cfg.ClockNowMs()
			d.PruneTerminalQueues()
		}
		return e.toReceiptInTx(d, sess, rec), nil
	})
	if err != nil && err.Code == model.ErrUnavailable {
		return model.QueueReceipt{}, completionUnknown(queueID)
	}
	return receipt, err
}
