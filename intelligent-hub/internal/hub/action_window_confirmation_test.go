package hub_test

import (
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func TestWithdrawnConfirmationCannotBeRebound(t *testing.T) {
	for _, name := range []string{"current", "withdrawn", "legacy"} {
		t.Run(name, func(t *testing.T) {
			eng, persistence, origin, sid, q := queueFixture(t, "", "confirm", nil)
			if name != "legacy" {
				_, err := store.Atomic(persistence, func(d *store.HubStoreData) (bool, *model.G2AError) {
					s := d.Sessions[sid]
					s.NegotiatedExtensions = append(s.NegotiatedExtensions, "org.mot.companion.action-window.v1")
					s.ActionWindow = "first-window"
					return true, nil
				})
				if err != nil {
					t.Fatal(err)
				}
				q.ActionWindow = "first-window"
			}
			if _, err := eng.HandleQueueSubmit("core-queue", sid, q); err == nil || err.Code != model.ErrConfirmationRequired || len(origin.calls) != 0 {
				t.Fatalf("initial submit should only prompt, not execute: %v / %d", err, len(origin.calls))
			}
			prompts := eng.Consent().SnapshotPending()["queue_prompts"].([]hub.PendingQueuePrompt)
			if len(prompts) != 1 {
				t.Fatalf("want one pending prompt, got %d", len(prompts))
			}
			if err := eng.OnTrustedConfirmationResult(sid, q.QueueID, prompts[0].QueueDigest, prompts[0].Fingerprint, true); err != nil || len(origin.calls) != 0 {
				t.Fatalf("confirmation ack must not be execution: %v / %d", err, len(origin.calls))
			}
			if name == "withdrawn" {
				if err := eng.HandleOriginPlayerEvent(model.OriginPlayerEvent{
					SlotID: "slot-queue", Kind: "player_command", Text: "撤回刚才未执行的操作",
					AuthenticatedRequestID: "test-authenticated-withdrawal",
				}); err != nil || len(origin.calls) != 0 {
					t.Fatalf("withdrawal acceptance must not execute or undo: %v / %d", err, len(origin.calls))
				}
				if _, err := eng.HandleQueueSubmit("core-queue", sid, q); err == nil || err.Code != model.ErrConflict {
					t.Fatalf("the old queue window must be rejected, got %v", err)
				}
				window, err := store.ReadOnly(persistence, func(d *store.HubStoreData) (string, *model.G2AError) {
					return d.Sessions[sid].ActionWindow, nil
				})
				if err != nil || window == "" || window == q.ActionWindow {
					t.Fatalf("auth withdrawal did not rotate window: %q / %v", window, err)
				}
				q.ActionWindow = window // Synthetic Core tries to relabel same queue + same digest.
				if receipt, err := eng.HandleQueueSubmit("core-queue", sid, q); err == nil || err.Code != model.ErrConflict || len(origin.calls) != 0 {
					t.Fatalf("old approval must not become new permission: %+v / %v / %d", receipt, err, len(origin.calls))
				}
				return
			}
			receipt, err := eng.HandleQueueSubmit("core-queue", sid, q)
			if err != nil || receipt.QueueState != "completed" || len(origin.calls) != 1 {
				t.Fatalf("unwithdrawn/legacy queues must execute once after legal confirmation: %+v / %v / %d", receipt, err, len(origin.calls))
			}
		})
	}
}
