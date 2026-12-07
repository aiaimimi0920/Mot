package hub_test

import (
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func TestSyncRejectsRegressingFullAndCrossEpochDelta(t *testing.T) {
	eng, p, _, _, _ := queueFixture(t, "", "allow", nil)
	base := int64(1)
	for _, frame := range []model.OriginSyncFrame{
		{SlotID: "slot-queue", Mode: "full", Epoch: 1, Rev: 0},
		{SlotID: "slot-queue", Mode: "delta", Epoch: 2, Rev: 2, BaseRev: &base},
	} {
		if err := eng.HandleOriginSync(frame); err == nil || err.Code != model.ErrStaleContext {
			t.Fatalf("unsafe sync accepted: %+v %v", frame, err)
		}
	}
	_, _ = store.ReadOnly(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
		v := d.SlotViews["slot-queue"]
		if v.Epoch != 1 || v.Rev != 1 || len(v.Methods) != 1 {
			t.Fatalf("rejected sync changed view: %+v", v)
		}
		return true, nil
	})
}

func TestForeignCallerCannotConsumeSessionRateBudget(t *testing.T) {
	eng, p, _, sid, _ := queueFixture(t, "", "allow", nil)
	for i := 0; i < 250; i++ {
		if err := eng.CheckSessionRateLimit("foreign-core", sid); err == nil || err.Code != model.ErrPermissionDenied {
			t.Fatalf("foreign request was not rejected: %v", err)
		}
	}
	_, _ = store.ReadOnly(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
		if d.Sessions[sid].RateWindowCount != 0 {
			t.Fatal("foreign caller consumed owner's rate budget")
		}
		return true, nil
	})
	if err := eng.CheckSessionRateLimit("core-queue", sid); err != nil {
		t.Fatal(err)
	}
}

func TestQueueAdmissionRejectsSlotConflictWithoutOrphan(t *testing.T) {
	for _, otherSession := range []bool{false, true} {
		t.Run(map[bool]string{false: "same_session", true: "other_session"}[otherSession], func(t *testing.T) {
			eng, _, origin, sid, q := queueFixture(t, "", "allow", nil)
			sid2, core2 := sid, "core-queue"
			if otherSession {
				auth, err := eng.HandleSessionAuthorize(model.WireVersion, "other-core", model.AuthorizeRequest{SlotID: "slot-queue"})
				if err != nil {
					t.Fatal(err)
				}
				sid2, core2 = auth.SessionID, "other-core"
			}
			started, release := make(chan struct{}), make(chan struct{})
			origin.handler = func(req model.OriginExecuteRequest) model.OriginExecuteReply {
				close(started)
				<-release
				return model.OriginExecuteReply{ExecutionID: req.ExecutionID, State: "succeeded"}
			}
			done := make(chan *model.G2AError, 1)
			go func() { _, err := eng.HandleQueueSubmit("core-queue", sid, q); done <- err }()
			select {
			case <-started:
			case <-time.After(time.Second):
				t.Fatal("first queue never dispatched")
			}
			q2 := q
			q2.QueueID = "Q-conflict"
			_, conflict := eng.HandleQueueSubmit(core2, sid2, q2)
			_, queryErr := eng.HandleQueueQuery(core2, sid2, q2.QueueID)
			close(release)
			if err := <-done; err != nil {
				t.Fatal(err)
			}
			if conflict == nil || conflict.Code != model.ErrConflict {
				t.Fatalf("expected slot conflict: %v", conflict)
			}
			if queryErr == nil || queryErr.Code != model.ErrNotFound {
				t.Fatalf("rejected queue left an orphan running record: %v", queryErr)
			}
		})
	}
}

func TestQueueRevalidatesPolicyBetweenStepsAndMoneyProhibit(t *testing.T) {
	eng, p, origin, sid, q := queueFixture(t, "", "allow", nil)
	q.Steps = append(q.Steps, model.QueueStep{StepIndex: 1, MethodID: "#01", Actor: "companion", Args: map[string]any{}})
	origin.handler = func(req model.OriginExecuteRequest) model.OriginExecuteReply {
		if err := eng.SetPolicyOverride("slot-queue", "#01", "companion", "prohibit"); err != nil {
			t.Fatal(err)
		}
		return model.OriginExecuteReply{ExecutionID: req.ExecutionID, State: "succeeded"}
	}
	receipt, err := eng.HandleQueueSubmit("core-queue", sid, q)
	if err != nil || receipt.QueueState != "aborted" || len(origin.calls) != 1 {
		t.Fatalf("policy revocation did not fence next step: %+v %v calls=%d", receipt, err, len(origin.calls))
	}
	_, _ = store.Atomic(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
		cap := d.Slots["slot-queue"].CapabilityByID["#01"]
		cap.RiskFlags = []string{"real_money"}
		d.Slots["slot-queue"].CapabilityByID["#01"] = cap
		return true, nil
	})
	q.QueueID = "Q-money"
	if _, err := eng.HandleQueueSubmit("core-queue", sid, q); err == nil || err.Code != model.ErrPermissionDenied {
		t.Fatalf("real_money overrode explicit prohibition: %v", err)
	}
}

func TestTrustedMutationsPublishOnlyAfterDurableCommit(t *testing.T) {
	for _, action := range []string{"presence", "resume", "revoke_scope"} {
		t.Run(action, func(t *testing.T) {
			ledger := filepath.Join(t.TempDir(), "ledger.json")
			eng, p, origin, sid, _ := queueFixture(t, ledger, "allow", nil)
			_, _ = store.Atomic(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
				if action == "resume" {
					d.Sessions[sid].State = "paused_awaiting_player"
				}
				d.ApprovedScopes["scope"] = true
				d.Sessions[sid].ScopeDigest = "scope"
				return true, nil
			})
			eng.Consent().RegisterResumePrompt(sid)
			events, unsub := eng.PushStream().Subscribe(sid, false)
			defer unsub()
			if err := os.Mkdir(ledger+".tmp", 0o700); err != nil {
				t.Fatal(err)
			}
			var gErr *model.G2AError
			switch action {
			case "presence":
				gErr = eng.OnPlayerPresenceChanged("slot-queue", false, 0)
			case "resume":
				gErr = eng.OnTrustedResumeDecision(sid, true)
			case "revoke_scope":
				gErr = eng.RevokeAutoJoinScope("scope", true)
			}
			if gErr == nil || gErr.Code != model.ErrUnavailable {
				t.Fatalf("persistence failure hidden: %v", gErr)
			}
			select {
			case ev := <-events:
				t.Fatalf("uncommitted mutation published %s", ev.Event)
			default:
			}
			if len(origin.calls) != 0 {
				t.Fatal("uncommitted mutation dispatched Origin side effects")
			}
			if action == "resume" && len(eng.Consent().SnapshotPending()["resume_prompts"].([]hub.PendingResumePrompt)) != 1 {
				t.Fatal("failed resume consumed prompt")
			}
		})
	}
}
