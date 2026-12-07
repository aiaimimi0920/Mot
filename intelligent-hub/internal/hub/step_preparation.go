package hub

import (
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

// Poll read-only; reserve under a durable transaction only once ready. The
// reservation rechecks every condition so the read-to-write gap grants nothing.
func prepareStepInTx(d *store.HubStoreData, sessionID, queueID string, stepIndex int, reserve bool) stepPrepOutcome {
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
	if !reserve {
		return stepPrepOutcome{kind: "ready"}
	}
	execID := generateID("exec")
	rec.CurrentExecutionID = &execID
	rec.StepReceipts[stepIndex].State = "executing"
	sess.ConsumptionUsed++
	methodID, actor := step.MethodID, step.Actor
	return stepPrepOutcome{
		kind: "ready", targetURL: slot.OriginExecuteURL,
		execReq: model.OriginExecuteRequest{
			SlotID: sess.Scope.SlotID, Epoch: view.Epoch, Kind: "invoke",
			ExecutionID: execID, MethodID: &methodID, Actor: &actor, Args: step.Args,
		},
	}
}
