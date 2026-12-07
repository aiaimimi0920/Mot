package store_test

import (
	"bytes"
	"encoding/json"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func collectionSlice[T any](empty bool) []T {
	if empty {
		return []T{}
	}
	return nil
}

func collectionFixture(empty bool) *store.HubStoreData {
	d := store.NewHubStoreData()
	d.SessionOrder = collectionSlice[string](empty)
	d.QueueOrder = collectionSlice[string](empty)
	d.ChatDedupOrder = collectionSlice[string](empty)
	d.AuditLog = collectionSlice[store.AuditEntry](empty)
	d.Slots["slot"] = &store.SlotRecord{
		SlotID: "slot", Capabilities: collectionSlice[model.CapabilityEntry](empty),
		CapabilityByID: map[string]model.CapabilityEntry{}, AllowlistedCores: map[string]bool{},
	}
	d.SlotViews["slot"] = &store.SlotView{
		SlotID: "slot", Epoch: 1, Rev: 3, StateBrief: map[string]any{},
		Methods: map[string]model.ActiveMethodGrant{
			"#05|player": {MethodID: "#05", Actor: "player", Readiness: "ready",
				Targets: collectionSlice[model.TargetCandidate](empty)},
		},
		SettledExecutions: map[string]model.OriginExecuteReply{},
		SettledOrder:      collectionSlice[string](empty), AllowedTimelineTags: collectionSlice[string](empty),
	}
	d.Sessions["session"] = &store.SessionRecord{
		SessionID: "session", State: "active", PlayerOnline: true,
		Scope: model.FrozenScope{SlotID: "slot",
			PermittedMethods: map[string][]string{"#05": collectionSlice[string](empty)}},
		NegotiatedExtensions: collectionSlice[string](empty),
	}
	d.Queues["session|queue"] = &store.QueueLedgerRecord{
		SessionID: "session", QueueID: "queue",
		Queue:        model.MethodCallQueue{Steps: collectionSlice[model.QueueStep](empty)},
		StepReceipts: collectionSlice[model.StepReceipt](empty),
	}
	return d
}

func cloneCollections(d *store.HubStoreData) map[string]any {
	return map[string]any{
		"session_order": d.SessionOrder, "queue_order": d.QueueOrder,
		"chat_dedup_order": d.ChatDedupOrder, "audit_log": d.AuditLog,
		"capabilities":        d.Slots["slot"].Capabilities,
		"targets":             d.SlotViews["slot"].Methods["#05|player"].Targets,
		"settled_order":       d.SlotViews["slot"].SettledOrder,
		"timeline_tags":       d.SlotViews["slot"].AllowedTimelineTags,
		"extensions":          d.Sessions["session"].NegotiatedExtensions,
		"permitted_actors":    d.Sessions["session"].Scope.PermittedMethods["#05"],
		"queue_steps":         d.Queues["session|queue"].Queue.Steps,
		"queue_step_receipts": d.Queues["session|queue"].StepReceipts,
	}
}

func marshalCloneTest(t *testing.T, value any) []byte {
	t.Helper()
	raw, err := json.Marshal(value)
	if err != nil {
		t.Fatal(err)
	}
	return raw
}

func TestClonePreservesNilAndEmptyCollections(t *testing.T) {
	for _, empty := range []bool{false, true} {
		name, expected := "nil", "null"
		if empty {
			name, expected = "empty", "[]"
		}
		t.Run(name, func(t *testing.T) {
			original := collectionFixture(empty)
			before := marshalCloneTest(t, cloneCollections(original))
			cloned := original.Clone()
			after := marshalCloneTest(t, cloneCollections(cloned))
			if !bytes.Equal(before, after) {
				t.Fatalf("Clone changed collection wire shapes:\nbefore=%s\nafter=%s", before, after)
			}
			var roundTrip map[string]json.RawMessage
			if err := json.Unmarshal(after, &roundTrip); err != nil {
				t.Fatal(err)
			}
			for field, value := range roundTrip {
				if string(value) != expected {
					t.Errorf("%s: expected %s, got %s", field, expected, value)
				}
			}
			if actual := marshalCloneTest(t, cloneCollections(original)); !bytes.Equal(before, actual) {
				t.Fatal("Clone modified its source collections")
			}
		})
	}
}

func TestAtomicResourceLimitRollbackPreservesEmptyTargetsAndOriginalState(t *testing.T) {
	p, err := store.NewPersistencePort("")
	if err != nil {
		t.Fatal(err)
	}
	defer p.Close()
	_, gErr := store.Atomic(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
		*d = *collectionFixture(true)
		return true, nil
	})
	if gErr != nil {
		t.Fatal(gErr)
	}
	before, _ := store.ReadOnly(p, func(d *store.HubStoreData) ([]byte, *model.G2AError) {
		return marshalCloneTest(t, d), nil
	})
	rejected := model.NewError(model.ErrResourceLimit, 429, "cooldown active")
	for attempt := 0; attempt < 2; attempt++ {
		_, failure := store.Atomic(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
			d.SlotViews["slot"].Rev++
			grant := d.SlotViews["slot"].Methods["#05|player"]
			grant.Targets = append(grant.Targets, model.TargetCandidate{TargetID: "discarded"})
			d.SlotViews["slot"].Methods["#05|player"] = grant
			d.Sessions["session"].State = "closed"
			d.AuditLog = append(d.AuditLog, store.AuditEntry{Category: "discarded"})
			return false, rejected
		})
		if failure != rejected {
			t.Fatalf("Atomic did not return the original resource_limit: %v", failure)
		}
		_, _ = store.ReadOnly(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
			if actual := marshalCloneTest(t, d); !bytes.Equal(before, actual) {
				t.Fatalf("rollback changed stored state:\nbefore=%s\nafter=%s", before, actual)
			}
			targets := d.SlotViews["slot"].Methods["#05|player"].Targets
			if targets == nil || len(targets) != 0 {
				t.Fatal("rollback changed empty targets into null or retained failed transaction data")
			}
			var roundTrip store.HubStoreData
			if err := json.Unmarshal(marshalCloneTest(t, d), &roundTrip); err != nil {
				t.Fatal(err)
			}
			if roundTrip.SlotViews["slot"].Methods["#05|player"].Targets == nil {
				t.Fatal("JSON roundtrip lost the empty targets array")
			}
			return true, nil
		})
	}
}
