package hub

import (
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

// Poll read-only, then recheck every precondition under the reservation lock
// before minting the execution ID. Only the store commits the reservation.
func prepareStepInTx(d *store.HubStoreData, sessionID, queueID string, stepIndex int, buildRequest bool) stepPrepOutcome {
	sess := d.Sessions[sessionID]
	rec := d.Queues[store.QueueKey(sessionID, queueID)]
	if sess == nil || rec == nil {
		return stepPrepOutcome{kind: "abort", reason: "session_or_queue_interrupted"}
	}
	view := d.SlotViews[sess.Scope.SlotID]
	slot := d.Slots[sess.Scope.SlotID]
	if view == nil || !sess.PlayerOnline || sess.State != "active" || rec.State != "running" || rec.Queue.Epoch != view.Epoch {
		return stepPrepOutcome{kind: "abort", reason: "session_or_queue_interrupted"}
	}
	if !queueActionWindowCurrent(sess, rec.Queue) {
		return stepPrepOutcome{kind: "abort", reason: "player_action_withdrawn"}
	}
	if sess.ConsumptionCap != nil && sess.ConsumptionUsed >= *sess.ConsumptionCap {
		return stepPrepOutcome{kind: "abort", reason: "consumption_cap_reached"}
	}
	step := rec.Queue.Steps[stepIndex]
	if err := validateStepAuthorization(d, sess, slot, rec, step); err != nil {
		return stepPrepOutcome{kind: "abort", reason: err.Message}
	}
	var grantPtr *model.ActiveMethodGrant
	if grant, ok := view.Methods[store.MethodKey(step.MethodID, step.Actor)]; ok {
		grantPtr = &grant
	}
	ready := resolveStepReadiness(grantPtr, step.Args)
	if ready == nil {
		return stepPrepOutcome{kind: "abort", reason: "target_disappeared_or_invalid"}
	}
	if *ready != "ready" {
		return stepPrepOutcome{kind: "wait"}
	}
	if !buildRequest {
		return stepPrepOutcome{kind: "ready"}
	}
	execID := generateID("exec")
	methodID, actor := step.MethodID, step.Actor
	return stepPrepOutcome{
		kind: "ready", targetURL: slot.OriginExecuteURL,
		execReq: model.OriginExecuteRequest{
			SlotID: sess.Scope.SlotID, Epoch: view.Epoch, Kind: "invoke",
			ExecutionID: execID, MethodID: &methodID, Actor: &actor, Args: step.Args,
		},
	}
}

func reserveStep(p *store.PersistencePort, sessionID, queueID string, stepIndex int) (stepPrepOutcome, *model.G2AError) {
	return store.ReserveQueueStep(p, sessionID, queueID, stepIndex, func(d *store.HubStoreData) (stepPrepOutcome, string) {
		out := prepareStepInTx(d, sessionID, queueID, stepIndex, true)
		return out, out.execReq.ExecutionID
	})
}
