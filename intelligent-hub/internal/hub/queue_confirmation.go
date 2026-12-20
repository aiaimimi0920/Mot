package hub

import (
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func (e *Engine) OnTrustedConfirmationResult(sessionID, queueID, queueDigest, fingerprint string, approved bool) *model.G2AError {
	return e.applyQueueConfirmation(nil, sessionID, queueID, queueDigest, fingerprint, approved)
}

// A signed-in web client is not the trusted native security UI. Keep slot
// ownership and real-money restrictions inside the same atomic decision.
func (e *Engine) OnSlotConfirmationResult(slotID, sessionID, queueID, queueDigest, fingerprint string, approved bool) *model.G2AError {
	if fingerprint == "" {
		return model.NewError(model.ErrInvalidArguments, 400, "Confirmation fingerprint required")
	}
	return e.applyQueueConfirmation(&slotID, sessionID, queueID, queueDigest, fingerprint, approved)
}

// originSlot is nil only for the trusted native security UI. Validate and commit
// before consuming the prompt or publishing a confirmation to the Core.
func (e *Engine) applyQueueConfirmation(originSlot *string, sessionID, queueID, queueDigest, fingerprint string, approved bool) *model.G2AError {
	eventName := ""
	var eventPayload map[string]any
	_, gErr := store.Atomic(e.persistence, func(d *store.HubStoreData) (struct{}, *model.G2AError) {
		sess := d.Sessions[sessionID]
		rec := d.Queues[store.QueueKey(sessionID, queueID)]
		if sess == nil || rec == nil {
			return struct{}{}, model.NewError(model.ErrNotFound, 404, "Unknown confirmation queue")
		}
		if originSlot != nil && (*originSlot == "" || *originSlot != sess.Scope.SlotID || rec.RequiresRealMoneyUI) {
			return struct{}{}, model.NewError(model.ErrPermissionDenied, 403, "Origin confirmation outside slot or requires native platform security UI")
		}
		if !sess.PlayerOnline || sess.State != "active" {
			return struct{}{}, model.NewError(model.ErrPermissionDenied, 403, "Session inactive or player offline")
		}
		if rec.State != "awaiting_confirmation" || (rec.ConfirmDeadlineMs > 0 && e.cfg.ClockNowMs() >= rec.ConfirmDeadlineMs) {
			return struct{}{}, model.NewError(model.ErrConflict, 409, "Queue is not awaiting confirmation")
		}
		if queueDigest == "" || queueDigest != rec.QueueDigest || (fingerprint != "" && fingerprint != rec.Fingerprint) {
			return struct{}{}, model.NewError(model.ErrConflict, 409, "Confirmation does not match queue digest or target fingerprint")
		}
		if rec.ApprovedDigest != nil {
			if !approved {
				return struct{}{}, model.NewError(model.ErrConflict, 409, "Queue confirmation already decided")
			}
			return struct{}{}, nil
		}
		if approved {
			dCopy := queueDigest
			rec.ApprovedDigest = &dCopy
			eventName = "queue.confirmed"
			eventPayload = map[string]any{"queue_id": queueID, "queue_digest": queueDigest}
		} else {
			rec.State = "cancelled"
			for i := range rec.StepReceipts {
				if rec.StepReceipts[i].State == "pending" {
					rec.StepReceipts[i].State = "cancelled"
				}
			}
			d.ConfirmCooldowns[sessionID+"|"+rec.Fingerprint] = e.cfg.ClockNowMs() + e.cfg.DefaultConfirmCooldownMs
			eventName = "queue.declined"
			eventPayload = map[string]any{"queue_id": queueID, "cooldown_ms": e.cfg.DefaultConfirmCooldownMs}
		}
		return struct{}{}, nil
	})
	if gErr != nil {
		return gErr
	}
	e.consent.PopQueuePrompt(sessionID, queueID)
	if eventName != "" {
		e.pushStream.PushEvent(sessionID, eventName, eventPayload)
	}
	return nil
}
