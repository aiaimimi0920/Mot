package hub

import (
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

// Admission and slot ownership commit together: rejected work never leaves a
// running ledger entry, and two sessions cannot dispatch concurrently on a slot.
func (e *Engine) acquireSlotQueueInTx(d *store.HubStoreData, sess *store.SessionRecord, incoming *store.QueueLedgerRecord) (*cancelTarget, *model.G2AError) {
	var cancelOut *cancelTarget
	for _, owner := range d.SessionsForSlot(sess.Scope.SlotID) {
		if owner.ActiveQueueID == nil {
			continue
		}
		prev := d.Queues[store.QueueKey(owner.SessionID, *owner.ActiveQueueID)]
		if prev == nil || prev == incoming || prev.State != "running" {
			continue
		}
		if owner.SessionID != sess.SessionID || !incoming.Queue.Supersedes {
			return nil, model.NewError(model.ErrConflict, 409, "Another queue owns this slot; only the same session may supersede its queue")
		}
		prev.State = "aborted"
		for i := range prev.StepReceipts {
			switch prev.StepReceipts[i].State {
			case "pending":
				prev.StepReceipts[i].State = "aborted"
			case "executing":
				prev.StepReceipts[i].State = "cancelled"
			}
		}
		if prev.CurrentExecutionID != nil {
			cancelOut = &cancelTarget{
				targetURL: d.Slots[sess.Scope.SlotID].OriginExecuteURL,
				slotID:    sess.Scope.SlotID, epoch: prev.Queue.Epoch,
				execID: *prev.CurrentExecutionID,
			}
			prev.CurrentExecutionID = nil
		}
		owner.ActiveQueueID = nil
	}
	qid := incoming.QueueID
	sess.ActiveQueueID = &qid
	return cancelOut, nil
}

// A frozen approval is not a permanent authorization: policy and scope can be
// revoked while an earlier sustained step is running.
func validateStepAuthorization(d *store.HubStoreData, sess *store.SessionRecord, slot *store.SlotRecord, rec *store.QueueLedgerRecord, step model.QueueStep) *model.G2AError {
	if slot == nil || slot.Disabled || !containsString(sess.Scope.PermittedMethods[step.MethodID], step.Actor) ||
		(sess.Scope.RoleKind == "independent_npc" && step.Actor == "player") {
		return model.NewError(model.ErrPermissionDenied, 403, "Current Scope no longer authorizes step")
	}
	capDef, ok := slot.CapabilityByID[step.MethodID]
	if !ok || !containsString(capDef.PermittedActors, step.Actor) {
		return model.NewError(model.ErrPermissionDenied, 403, "Current capability no longer authorizes step")
	}
	if err := store.ValidateArgsAgainstSchema(step.Args, capDef.ParamsSchema); err != nil {
		return err
	}
	policy := capDef.DefaultPolicy
	if override, ok := d.PolicyOverrides[store.PolicyKey(slot.SlotID, step.MethodID, step.Actor)]; ok {
		policy = override
	}
	if policy == "prohibit" {
		return model.NewError(model.ErrPermissionDenied, 403, "Step prohibited by current policy")
	}
	realMoney := containsString(capDef.RiskFlags, "real_money")
	needsConfirmation := policy == "confirm" || realMoney || (rec.Queue.Trigger == "proactive" && step.Actor == "player")
	if needsConfirmation && (rec.ApprovedDigest == nil || *rec.ApprovedDigest != rec.QueueDigest ||
		(realMoney && !rec.RequiresRealMoneyUI)) {
		return model.NewError(model.ErrPermissionDenied, 403, "Current policy requires a new confirmation")
	}
	return nil
}
