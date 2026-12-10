package hub

import (
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/jcs"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func TestLifecycleWakeAfterSuccessfulCommits(t *testing.T) {
	p, err := store.NewPersistencePort("")
	if err != nil {
		t.Fatal(err)
	}
	defer p.Close()
	e := NewEngine(DefaultConfig(), p, nil, nil, nil)
	wake, unsubscribe := e.SubscribeLifecycleWake()
	defer unsubscribe()
	other, stopOther := e.SubscribeLifecycleWake()
	defer stopOther()
	expect := func(ch <-chan struct{}, want bool) {
		t.Helper()
		select {
		case <-ch:
			if !want {
				t.Fatal("unexpected wake")
			}
		default:
			if want {
				t.Fatal("missing wake")
			}
		}
	}
	caps := []model.CapabilityEntry{}
	digest, err := jcs.DigestSHA256("g2a.cap.v1", caps)
	if err != nil {
		t.Fatal(err)
	}
	if err := e.HandleOriginCapabilities(model.OriginCapabilitiesPayload{
		SlotID: "test", Capabilities: caps, CapabilityTableDigest: digest,
	}); err != nil {
		t.Fatal(err)
	}
	expect(wake, true)
	expect(other, true)
	full := model.OriginSyncFrame{SlotID: "test", Epoch: 1, Rev: 1, Mode: "full"}
	if err := e.HandleOriginSync(full); err != nil {
		t.Fatal(err)
	}
	expect(wake, true)
	if err := e.HandleOriginSync(model.OriginSyncFrame{
		SlotID: "test", Epoch: 1, Rev: 2, Mode: "delta", BaseRev: &full.Rev,
	}); err != nil {
		t.Fatal(err)
	}
	expect(wake, false)
	if err := e.HandleOriginSync(full); err == nil {
		t.Fatal("expected rejection of stale full frame")
	}
	expect(wake, false)
	if err := e.OnPlayerPresenceChanged("test", true, 1); err != nil {
		t.Fatal(err)
	}
	expect(wake, true)
	stopOther()
	expect(other, true) // Full sync and presence changes coalesced.
	expect(other, false)
	if err := e.HandleOriginPlayerEvent(model.OriginPlayerEvent{SlotID: "test", Kind: "player_command"}); err != nil {
		t.Fatal(err)
	}
	expect(wake, true)
	expect(other, false)
}
