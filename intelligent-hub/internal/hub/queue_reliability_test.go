package hub_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/jcs"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func queueFixture(t *testing.T, ledger, policy string, cap *int64) (*hub.Engine, *store.PersistencePort, *fakeOrigin, string, model.MethodCallQueue) {
	t.Helper()
	p, err := store.NewPersistencePort(ledger)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = p.Close() })
	cfg := hub.DefaultConfig()
	cfg.AutoApproveScope = true
	origin := &fakeOrigin{}
	eng := hub.NewEngine(cfg, p, origin, nil, nil)
	caps := []model.CapabilityEntry{{
		MethodID: "#01", Name: "act", PermittedActors: []string{"companion"},
		ParamsSchema: map[string]any{"type": "object"}, DefaultPolicy: policy,
	}}
	digest, _ := jcs.DigestSHA256("g2a.cap.v1", caps)
	if err := eng.HandleOriginCapabilities(model.OriginCapabilitiesPayload{
		SlotID: "slot-queue", RoleKind: "companion", BillingMode: "player_metered",
		CapabilityTableDigest: digest, Capabilities: caps, OriginExecuteURL: "mem://queue",
	}); err != nil {
		t.Fatal(err)
	}
	if err := eng.HandleOriginSync(model.OriginSyncFrame{
		SlotID: "slot-queue", Epoch: 1, Rev: 1, Mode: "full",
		StateBrief: map[string]any{}, SignificantEvent: true,
		UpsertedMethods: []model.ActiveMethodGrant{{MethodID: "#01", Actor: "companion", Readiness: "ready"}},
	}); err != nil {
		t.Fatal(err)
	}
	auth, gErr := eng.HandleSessionAuthorize(model.WireVersion, "core-queue", model.AuthorizeRequest{
		SlotID: "slot-queue", ConsumptionCap: cap,
	})
	if gErr != nil {
		t.Fatal(gErr)
	}
	q := model.MethodCallQueue{
		QueueID: "Q-reliable", Epoch: 1, BasedOnRev: 1, Trigger: "player_command",
		Steps: []model.QueueStep{{StepIndex: 0, MethodID: "#01", Actor: "companion", Args: map[string]any{}}},
	}
	return eng, p, origin, auth.SessionID, q
}

func TestQueueTerminalPersistenceFailureIsNotSuccess(t *testing.T) {
	for _, state := range []string{"succeeded", "failed"} {
		t.Run(state, func(t *testing.T) {
			ledger := filepath.Join(t.TempDir(), "ledger.json")
			eng, _, origin, sid, q := queueFixture(t, ledger, "allow", nil)
			origin.handler = func(req model.OriginExecuteRequest) model.OriginExecuteReply {
				raw, err := os.ReadFile(ledger)
				if err != nil {
					t.Fatal(err)
				}
				var durable store.HubStoreData
				if err := json.Unmarshal(raw, &durable); err != nil {
					t.Fatal(err)
				}
				r := durable.Queues[store.QueueKey(sid, q.QueueID)]
				sess := durable.Sessions[sid]
				if r == nil || r.State != "running" || r.CurrentExecutionID == nil ||
					*r.CurrentExecutionID != req.ExecutionID || r.StepReceipts[0].State != "executing" ||
					sess == nil || sess.ConsumptionUsed != 1 {
					t.Fatal("Origin invoked before the execution ID, receipt and consumption were durable")
				}
				// Block only the terminal write, after durable acceptance and dispatch.
				if err := os.Mkdir(ledger+".tmp", 0o700); err != nil {
					t.Fatal(err)
				}
				return model.OriginExecuteReply{ExecutionID: req.ExecutionID, State: state}
			}
			rec, gErr := eng.HandleQueueSubmit("core-queue", sid, q)
			if gErr == nil || gErr.Code != model.ErrOutcomeUnknown || gErr.HTTPStatus != 504 {
				t.Fatalf("effect already dispatched: need outcome_unknown, got receipt=%+v error=%v", rec, gErr)
			}
			queried, gErr := eng.HandleQueueQuery("core-queue", sid, q.QueueID)
			if state == "succeeded" && gErr != nil && gErr.Code == model.ErrOutcomeUnknown && gErr.HTTPStatus == 504 {
				// This query attempted a ledger-only reconciliation, but storage is still blocked.
			} else if gErr != nil || queried.QueueID != q.QueueID || queried.QueueState != "running" {
				t.Fatalf("failed durable terminal transition must not report completion: %+v %v", queried, gErr)
			}
			if len(origin.calls) != 1 {
				t.Fatalf("unexpected duplicate effects: %d", len(origin.calls))
			}
		})
	}
}

func TestQueueReplayAfterConsumptionAndContextAdvance(t *testing.T) {
	limit := int64(1)
	eng, _, origin, sid, q := queueFixture(t, "", "allow", &limit)
	first, gErr := eng.HandleQueueSubmit("core-queue", sid, q)
	if gErr != nil || first.QueueState != "completed" {
		t.Fatalf("first submit: %+v %v", first, gErr)
	}
	if gErr := eng.HandleOriginSync(model.OriginSyncFrame{
		SlotID: "slot-queue", Epoch: 1, Rev: 2, Mode: "full", SignificantEvent: true,
		StateBrief:      map[string]any{"changed": true},
		UpsertedMethods: []model.ActiveMethodGrant{{MethodID: "#01", Actor: "companion", Readiness: "ready"}},
	}); gErr != nil {
		t.Fatal(gErr)
	}
	replay, gErr := eng.HandleQueueSubmit("core-queue", sid, q)
	if gErr != nil || replay.QueueID != first.QueueID || replay.QueueState != "completed" {
		t.Fatalf("accepted queue replay must survive cap/rev changes: %+v %v", replay, gErr)
	}
	if len(origin.calls) != 1 {
		t.Fatalf("replay executed another effect: %d", len(origin.calls))
	}
	if _, gErr = eng.HandleQueueSubmit("another-core", sid, q); gErr == nil || gErr.Code != model.ErrPermissionDenied {
		t.Fatalf("replay must preserve caller isolation: %v", gErr)
	}
	q.QueueID = "Q-new"
	if _, gErr = eng.HandleQueueSubmit("core-queue", sid, q); gErr == nil || gErr.Code != model.ErrResourceLimit {
		t.Fatalf("new work must still enforce consumption cap: %v", gErr)
	}
}

func TestOriginQueueApprovalBindsSlotAndDigest(t *testing.T) {
	for _, bad := range []string{"slot", "missing_slot", "digest", "missing_digest"} {
		t.Run(bad, func(t *testing.T) {
			eng, _, origin, sid, q := queueFixture(t, "", "confirm", nil)
			if _, err := eng.HandleQueueSubmit("core-queue", sid, q); err == nil || err.Code != model.ErrConfirmationRequired {
				t.Fatalf("expected confirmation: %v", err)
			}
			prompts := eng.Consent().SnapshotPending()["queue_prompts"].([]hub.PendingQueuePrompt)
			if len(prompts) != 1 {
				t.Fatalf("expected one prompt, got %d", len(prompts))
			}
			ev := model.OriginPlayerEvent{
				SlotID: "slot-queue", Kind: "queue_approval", SessionID: sid,
				QueueID: q.QueueID, QueueDigest: prompts[0].QueueDigest, Approved: true,
			}
			switch bad {
			case "slot":
				ev.SlotID = "another-slot"
			case "missing_slot":
				ev.SlotID = ""
			case "digest":
				ev.QueueDigest = "sha256:wrong"
			case "missing_digest":
				ev.QueueDigest = ""
			}
			if err := eng.HandleOriginPlayerEvent(ev); err == nil {
				t.Fatal("invalid approval was accepted")
			}
			if pending := eng.Consent().SnapshotPending()["queue_prompts"].([]hub.PendingQueuePrompt); len(pending) != 1 {
				t.Fatal("invalid approval consumed the prompt")
			}
			ev.SlotID, ev.QueueDigest = "slot-queue", prompts[0].QueueDigest
			if err := eng.HandleOriginPlayerEvent(ev); err != nil {
				t.Fatal(err)
			}
			rec, err := eng.HandleQueueSubmit("core-queue", sid, q)
			if err != nil || rec.QueueState != "completed" || len(origin.calls) != 1 {
				t.Fatalf("valid approval failed: %+v %v", rec, err)
			}
		})
	}
}

func TestQueueApprovalPersistsBeforePromptAndPush(t *testing.T) {
	ledger := filepath.Join(t.TempDir(), "ledger.json")
	eng, _, _, sid, q := queueFixture(t, ledger, "confirm", nil)
	if _, err := eng.HandleQueueSubmit("core-queue", sid, q); err == nil || err.Code != model.ErrConfirmationRequired {
		t.Fatalf("expected confirmation: %v", err)
	}
	prompt := eng.Consent().SnapshotPending()["queue_prompts"].([]hub.PendingQueuePrompt)[0]
	events, unsub := eng.PushStream().Subscribe(sid, false)
	defer unsub()
	blocker := ledger + ".tmp"
	if err := os.Mkdir(blocker, 0o700); err != nil {
		t.Fatal(err)
	}
	gErr := eng.OnTrustedConfirmationResult(sid, q.QueueID, prompt.QueueDigest, prompt.Fingerprint, true)
	if gErr == nil || gErr.Code != model.ErrUnavailable {
		t.Fatalf("expected persistence rejection, got %v", gErr)
	}
	if pending := eng.Consent().SnapshotPending()["queue_prompts"].([]hub.PendingQueuePrompt); len(pending) != 1 {
		t.Fatal("failed persistence consumed the prompt")
	}
	select {
	case event := <-events:
		t.Fatalf("failed persistence emitted %s", event.Event)
	default:
	}
	if err := os.Remove(blocker); err != nil {
		t.Fatal(err)
	}
	if err := eng.OnTrustedConfirmationResult(sid, q.QueueID, prompt.QueueDigest, prompt.Fingerprint, true); err != nil {
		t.Fatal(err)
	}
	select {
	case event := <-events:
		if event.Event != "queue.confirmed" {
			t.Fatalf("unexpected event: %s", event.Event)
		}
	default:
		t.Fatal("durable approval did not emit confirmation")
	}
	if err := eng.OnTrustedConfirmationResult(sid, q.QueueID, prompt.QueueDigest, prompt.Fingerprint, true); err != nil {
		t.Fatalf("identical decision retry should be idempotent: %v", err)
	}
	if err := eng.OnTrustedConfirmationResult(sid, q.QueueID, prompt.QueueDigest, prompt.Fingerprint, false); err == nil || err.Code != model.ErrConflict {
		t.Fatalf("opposite decision after approval must conflict: %v", err)
	}
	select {
	case event := <-events:
		t.Fatalf("repeated decision emitted %s", event.Event)
	default:
	}
	rec, err := eng.HandleQueueSubmit("core-queue", sid, q)
	if err != nil || rec.QueueState != "completed" {
		t.Fatalf("durable approval should remain usable: %+v %v", rec, err)
	}
}
