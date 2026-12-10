package hub_test

import (
	"path/filepath"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func TestAudioProjectionRetainsOmittedDeltaAndClearsExplicitlyOrOnNewEpoch(t *testing.T) {
	p, err := store.NewPersistencePort(filepath.Join(t.TempDir(), "hub-ledger.json"))
	if err != nil {
		t.Fatal(err)
	}
	defer p.Close()
	if _, gErr := store.Atomic(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
		for _, session := range []struct {
			id    string
			allow bool
		}{{"speaker", true}, {"reader", false}} {
			d.RegisterSession(&store.SessionRecord{
				SessionID: session.id, CallerCoreID: "core",
				State: "active", PlayerOnline: true,
				Scope: model.FrozenScope{SlotID: "slot", AllowAudio: session.allow},
			})
		}
		return true, nil
	}); gErr != nil {
		t.Fatal(gErr)
	}
	cfg := hub.DefaultConfig()
	now := int64(10000)
	cfg.ClockNowMs = func() int64 { return now }
	engine := hub.NewEngine(cfg, p, nil, nil, nil)
	apply := func(frame model.OriginSyncFrame) {
		t.Helper()
		frame.SlotID = "slot"
		if gErr := engine.HandleOriginSync(frame); gErr != nil {
			t.Fatal(gErr)
		}
	}
	expectAudio := func(session string, expected string) {
		t.Helper()
		now += 60000
		projected, gErr := engine.HandleContextPull("core", session)
		if gErr != nil {
			t.Fatal(gErr)
		}
		got, _ := projected.AudioRef["modality"].(string)
		if got != expected {
			t.Fatalf("%s: modality %q, want %q", session, got, expected)
		}
	}
	voice := map[string]any{"modality": "voice"}
	apply(model.OriginSyncFrame{Epoch: 1, Rev: 1, Mode: "full", AudioRef: voice})
	expectAudio("speaker", "voice")
	expectAudio("reader", "")
	baseline := int64(1)
	apply(model.OriginSyncFrame{Epoch: 1, Rev: 2, BaseRev: &baseline, Mode: "delta"})
	expectAudio("speaker", "voice")
	baseline++
	apply(model.OriginSyncFrame{Epoch: 1, Rev: 3, BaseRev: &baseline, Mode: "delta", AudioRef: map[string]any{}})
	expectAudio("speaker", "")
	baseline++
	apply(model.OriginSyncFrame{Epoch: 1, Rev: 4, BaseRev: &baseline, Mode: "delta", AudioRef: voice})
	apply(model.OriginSyncFrame{Epoch: 2, Rev: 1, Mode: "full"})
	expectAudio("speaker", "")
}
