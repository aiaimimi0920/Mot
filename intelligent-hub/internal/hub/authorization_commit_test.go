package hub_test

import (
	"testing"
	"time"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func TestAuthorizationRevalidatesPolicyAndIdentityAfterConsent(t *testing.T) {
	for _, change := range []string{"capability", "allowlist", "player_identity"} {
		t.Run(change, func(t *testing.T) {
			_, p, origin, _, _ := queueFixture(t, "", "allow", nil)
			consent := hub.NewTrustedConsentBroker(false)
			eng := hub.NewEngine(hub.DefaultConfig(), p, origin, nil, consent)
			changed := make(chan struct{}, 1)
			consent.SetOnChange(func() {
				select {
				case changed <- struct{}{}:
				default:
				}
			})
			done := make(chan *model.G2AError, 1)
			go func() {
				_, err := eng.HandleSessionAuthorize(model.WireVersion, "new-core", model.AuthorizeRequest{SlotID: "slot-queue"})
				done <- err
			}()
			select {
			case <-changed:
			case <-time.After(time.Second):
				t.Fatal("consent prompt was not created")
			}
			prompts := consent.SnapshotPending()["scope_prompts"].([]hub.PendingScopePrompt)
			if len(prompts) != 1 {
				t.Fatalf("want one consent prompt, got %d", len(prompts))
			}
			_, err := store.Atomic(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
				slot := d.Slots["slot-queue"]
				switch change {
				case "capability":
					slot.CapabilityTableDigest = "sha256:changed"
				case "allowlist":
					slot.AllowlistEnabled = true
					slot.AllowlistedCores = map[string]bool{"other-core": true}
				case "player_identity":
					slot.PlayerID = "another-player"
				}
				return true, nil
			})
			if err != nil {
				t.Fatal(err)
			}
			consent.DecideScope(prompts[0].PromptID, true, true)
			select {
			case err := <-done:
				if err == nil {
					t.Fatal("stale consent committed authorization")
				}
			case <-time.After(time.Second):
				t.Fatal("authorization did not settle")
			}
			_, _ = store.ReadOnly(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
				for _, sess := range d.Sessions {
					if sess.CallerCoreID == "new-core" {
						t.Fatal("rejected stale consent registered session")
					}
				}
				if len(d.ApprovedScopes) != 0 {
					t.Fatal("rejected stale consent remembered auto-join")
				}
				return true, nil
			})
		})
	}
}
