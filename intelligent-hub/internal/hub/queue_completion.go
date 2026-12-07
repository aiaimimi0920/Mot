package hub

import (
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func (e *Engine) abortRemainingSteps(sessionID, queueID string, fromIndex int, reason string) (model.QueueReceipt, *model.G2AError) {
	receipt, gErr := store.Atomic(e.persistence, func(d *store.HubStoreData) (model.QueueReceipt, *model.G2AError) {
		sess := d.Sessions[sessionID]
		rec := d.Queues[store.QueueKey(sessionID, queueID)]
		rec.CurrentExecutionID = nil
		if rec.State == "running" {
			rec.State = "aborted"
		}
		for idx := fromIndex; idx < len(rec.StepReceipts); idx++ {
			if rec.StepReceipts[idx].State == "pending" || rec.StepReceipts[idx].State == "executing" {
				rec.StepReceipts[idx].State = "aborted"
				rCopy := reason
				rec.StepReceipts[idx].FailureReason = &rCopy
			}
		}
		if sess.ActiveQueueID != nil && *sess.ActiveQueueID == queueID {
			sess.ActiveQueueID = nil
		}
		sess.LastContextPushMs = e.cfg.ClockNowMs()
		d.PruneTerminalQueues()
		return e.toReceiptInTx(d, sess, rec), nil
	})
	return receipt, terminalPersistenceError(gErr)
}

func (e *Engine) finalizeCompletedQueue(sessionID, queueID string) (model.QueueReceipt, *model.G2AError) {
	receipt, gErr := store.Atomic(e.persistence, func(d *store.HubStoreData) (model.QueueReceipt, *model.G2AError) {
		sess := d.Sessions[sessionID]
		rec := d.Queues[store.QueueKey(sessionID, queueID)]
		rec.CurrentExecutionID = nil
		if rec.State == "running" {
			rec.State = "completed"
		}
		if sess.ActiveQueueID != nil && *sess.ActiveQueueID == queueID {
			sess.ActiveQueueID = nil
		}
		sess.LastContextPushMs = e.cfg.ClockNowMs()
		d.PruneTerminalQueues()
		return e.toReceiptInTx(d, sess, rec), nil
	})
	if gErr != nil && gErr.Code == model.ErrUnavailable {
		return model.QueueReceipt{}, completionUnknown(queueID)
	}
	return receipt, gErr
}

func terminalPersistenceError(gErr *model.G2AError) *model.G2AError {
	if gErr != nil && gErr.Code == model.ErrUnavailable {
		// Acceptance/effects already happened; 503 not_accepted would invite
		// unsafe retries. The caller must reconcile the original queue_id.
		return model.NewError(model.ErrOutcomeUnknown, 504, "Queue accepted but terminal ledger persistence failed; query the original queue_id")
	}
	return gErr
}
