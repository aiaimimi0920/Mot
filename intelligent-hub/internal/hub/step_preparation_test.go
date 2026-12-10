package hub

import (
	"bytes"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func seedStepPreparationFixture(d *store.HubStoreData, stepCount int) {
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
		Queue:        model.MethodCallQueue{Epoch: 1, Trigger: "player_command"},
		StepReceipts: make([]model.StepReceipt, stepCount),
	}
	for i := range stepCount {
		rec.Queue.Steps = append(rec.Queue.Steps, model.QueueStep{
			StepIndex: i, MethodID: "act", Actor: "companion", Args: map[string]any{},
		})
		rec.StepReceipts[i] = model.StepReceipt{StepIndex: i, State: "pending"}
	}
	d.RegisterQueue(store.QueueKey("s", "q"), rec)
}

func TestStepPreflightIsReadOnlyAndReservationRevalidates(t *testing.T) {
	p, err := store.NewPersistencePort("")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = p.Close() })
	// No background writer runs for this in-memory fixture.
	d, _ := store.MutateVolatile(p, func(d *store.HubStoreData) (*store.HubStoreData, *model.G2AError) {
		seedStepPreparationFixture(d, 1)
		return d, nil
	})
	rec, sess := d.Queues[store.QueueKey("s", "q")], d.Sessions["s"]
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
	if out, err := reserveStep(p, "s", "q", 0); err != nil || out.kind != "abort" {
		t.Fatalf("reservation ignored policy change after preflight: %+v %v", out, err)
	}
	delete(d.PolicyOverrides, store.PolicyKey("slot", "act", "companion"))
	out, ge := reserveStep(p, "s", "q", 0)
	if ge != nil || out.kind != "ready" || out.execReq.ExecutionID == "" {
		t.Fatalf("reservation did not allocate execution: %+v %v", out, ge)
	}
	if sess.ConsumptionUsed != 1 || rec.StepReceipts[0].State != "executing" ||
		rec.CurrentExecutionID == nil || *rec.CurrentExecutionID != out.execReq.ExecutionID {
		t.Fatal("reservation did not record dispatch")
	}
}

func TestStepReservationPersistenceFailureRollsBack(t *testing.T) {
	path := filepath.Join(t.TempDir(), "ledger.json")
	p, err := store.NewPersistencePort(path)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = p.Close() })
	_, ge := store.Atomic(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
		seedStepPreparationFixture(d, 1)
		d.SlotViews["slot"].Methods["act|companion"] = model.ActiveMethodGrant{
			MethodID: "act", Actor: "companion", Readiness: "ready",
		}
		return true, nil
	})
	if ge != nil {
		t.Fatal(ge)
	}
	before, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(path+".tmp", 0o700); err != nil {
		t.Fatal(err)
	}
	_, _ = store.MutateVolatile(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
		d.SlotViews["slot"].Rev = 2
		return true, nil
	})
	e := NewEngine(DefaultConfig(), p, nil, nil, nil)
	if out := e.waitUntilStepReadyOrAbort("s", "q", 0); out.kind != "abort" ||
		out.reason != "Failed to persist ledger" || out.execReq.ExecutionID != "" {
		t.Fatalf("failed persistence did not stop dispatch: %+v", out)
	}
	ok, _ := store.ReadOnly(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
		rec := d.Queues[store.QueueKey("s", "q")]
		return rec.CurrentExecutionID == nil && rec.StepReceipts[0].State == "pending" &&
			d.Sessions["s"].ConsumptionUsed == 0 && d.SlotViews["slot"].Rev == 2, nil
	})
	if !ok {
		t.Fatal("rollback lost unrelated live state or left a failed reservation")
	}
	after, err := os.ReadFile(path)
	if err != nil || !bytes.Equal(before, after) {
		t.Fatalf("failed reservation changed durable ledger: %v", err)
	}
	if err := os.Rename(path+".tmp", path+".unblocked"); err != nil {
		t.Fatal(err)
	}
	if err := p.Flush(); err != nil {
		t.Fatal(err)
	}
	recovered, err := os.ReadFile(path)
	if err != nil || bytes.Equal(before, recovered) {
		t.Fatalf("rollback cleared the dirty flag for an earlier update: %v", err)
	}
}

func BenchmarkDurableStepReservation15(b *testing.B) {
	const steps = 15
	p, err := store.NewPersistencePort(filepath.Join(b.TempDir(), "ledger.json"))
	if err != nil {
		b.Fatal(err)
	}
	b.Cleanup(func() {
		if err := p.Close(); err != nil {
			b.Error(err)
		}
	})
	_, ge := store.Atomic(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
		seedStepPreparationFixture(d, steps)
		d.SlotViews["slot"].Methods["act|companion"] = model.ActiveMethodGrant{
			MethodID: "act", Actor: "companion", Readiness: "ready",
		}
		published := strings.Repeat("x", 12<<10)
		for i := range 32 {
			key := fmt.Sprintf("other-%d", i)
			d.SlotViews[key] = &store.SlotView{SlotID: key, StateBrief: map[string]any{"published": published}}
		}
		return true, nil
	})
	if ge != nil {
		b.Fatal(ge)
	}
	e := NewEngine(DefaultConfig(), p, nil, nil, nil)
	b.ReportAllocs()
	b.ResetTimer()
	for range b.N {
		for i := range steps {
			prep := e.waitUntilStepReadyOrAbort("s", "q", i)
			if prep.kind != "ready" {
				b.Fatal(prep)
			}
			e.recordStepOutcome("s", "q", i, model.OriginExecuteReply{
				ExecutionID: prep.execReq.ExecutionID, State: "succeeded",
			})
		}
	}
}
