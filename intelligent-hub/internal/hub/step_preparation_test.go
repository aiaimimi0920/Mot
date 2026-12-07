package hub

import (
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func TestStepPreflightIsReadOnlyAndReservationRevalidates(t *testing.T) {
	d := store.NewHubStoreData()
	d.Slots["slot"] = &store.SlotRecord{
		SlotID: "slot", OriginExecuteURL: "mem://origin",
		CapabilityByID: map[string]model.CapabilityEntry{
			"act": {MethodID: "act", PermittedActors: []string{"companion"}, DefaultPolicy: "allow"},
		},
	}
	d.SlotViews["slot"] = &store.SlotView{
		Epoch: 1, Methods: map[string]model.ActiveMethodGrant{
			"act|companion": {MethodID: "act", Actor: "companion", Readiness: "staged"},
		},
	}
	sess := &store.SessionRecord{
		SessionID: "s", State: "active", PlayerOnline: true,
		Scope: model.FrozenScope{SlotID: "slot", PermittedMethods: map[string][]string{"act": {"companion"}}},
	}
	d.RegisterSession(sess)
	rec := &store.QueueLedgerRecord{
		QueueID: "q", SessionID: "s", State: "running",
		Queue: model.MethodCallQueue{Epoch: 1, Trigger: "player_command", Steps: []model.QueueStep{
			{StepIndex: 0, MethodID: "act", Actor: "companion", Args: map[string]any{}},
		}},
		StepReceipts: []model.StepReceipt{{State: "pending"}},
	}
	d.RegisterQueue(store.QueueKey("s", "q"), rec)
	if out := prepareStepInTx(d, "s", "q", 0, false); out.kind != "wait" {
		t.Fatalf("expected read-only staged wait, got %+v", out)
	}
	grant := d.SlotViews["slot"].Methods["act|companion"]
	grant.Readiness = "ready"
	d.SlotViews["slot"].Methods["act|companion"] = grant
	if out := prepareStepInTx(d, "s", "q", 0, false); out.kind != "ready" {
		t.Fatalf("expected ready preflight, got %+v", out)
	}
	if rec.CurrentExecutionID != nil || sess.ConsumptionUsed != 0 || rec.StepReceipts[0].State != "pending" {
		t.Fatal("read-only preflight mutated execution ledger")
	}
	d.PolicyOverrides[store.PolicyKey("slot", "act", "companion")] = "prohibit"
	if out := prepareStepInTx(d, "s", "q", 0, true); out.kind != "abort" {
		t.Fatalf("reservation ignored policy change after preflight: %+v", out)
	}
	delete(d.PolicyOverrides, store.PolicyKey("slot", "act", "companion"))
	if out := prepareStepInTx(d, "s", "q", 0, true); out.kind != "ready" || out.execReq.ExecutionID == "" {
		t.Fatalf("reservation did not allocate execution: %+v", out)
	}
	if sess.ConsumptionUsed != 1 || rec.StepReceipts[0].State != "executing" {
		t.Fatal("reservation did not record dispatch")
	}
}
