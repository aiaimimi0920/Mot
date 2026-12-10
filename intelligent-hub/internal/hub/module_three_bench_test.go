package hub_test

import (
	"fmt"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func BenchmarkHubOriginSyncAndProjectContext(b *testing.B) {
	p, err := store.NewPersistencePort("")
	if err != nil {
		b.Fatal(err)
	}
	defer p.Close()
	grants := make([]model.ActiveMethodGrant, 40)
	allowed := make(map[string][]string)
	for i := range grants {
		id := fmt.Sprintf("method-%02d", i)
		grants[i] = model.ActiveMethodGrant{MethodID: id, Actor: "player", Readiness: "ready"}
		if i%5 == 0 {
			allowed[id] = []string{"player"}
		}
	}
	if _, gErr := store.Atomic(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
		d.RegisterSession(&store.SessionRecord{SessionID: "player", CallerCoreID: "core",
			State: "active", PlayerOnline: true,
			Scope: model.FrozenScope{SlotID: "slot", PermittedMethods: allowed}})
		return true, nil
	}); gErr != nil {
		b.Fatal(gErr)
	}
	cfg := hub.DefaultConfig()
	now := int64(10000)
	cfg.ClockNowMs = func() int64 { return now }
	engine := hub.NewEngine(cfg, p, nil, nil, nil)
	if gErr := engine.HandleOriginSync(model.OriginSyncFrame{
		SlotID: "slot", Epoch: 1, Rev: 1, Mode: "full", UpsertedMethods: grants,
	}); gErr != nil {
		b.Fatal(gErr)
	}
	base := int64(1)
	delta := model.OriginSyncFrame{SlotID: "slot", Epoch: 1, Mode: "delta", BaseRev: &base,
		StateBrief: map[string]any{"phase": "ready", "count": 42}}
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		now += 60000
		delta.Rev = base + 1
		if gErr := engine.HandleOriginSync(delta); gErr != nil {
			b.Fatal(gErr)
		}
		ctx, gErr := engine.HandleContextPull("core", "player")
		if gErr != nil || ctx.Rev != delta.Rev || len(ctx.ActiveMethods) != len(allowed) {
			b.Fatalf("unexpected projection: %v", gErr)
		}
		base++
	}
}
