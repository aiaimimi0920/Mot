package hub_test

import (
	"bytes"
	"encoding/json"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func TestProjectedTargetlessMethodsUseArraysWithoutExpandingScope(t *testing.T) {
	for _, input := range []string{
		`{"method_id":"#05","actor":"player","readiness":"ready"}`,
		`{"method_id":"#05","actor":"player","readiness":"ready","targets":null}`,
		`{"method_id":"#05","actor":"player","readiness":"ready","targets":[]}`,
	} {
		t.Run(input, func(t *testing.T) {
			var grant model.ActiveMethodGrant
			if err := json.Unmarshal([]byte(input), &grant); err != nil {
				t.Fatal(err)
			}
			sourceWasNil := grant.Targets == nil
			p, err := store.NewPersistencePort("")
			if err != nil {
				t.Fatal(err)
			}
			defer p.Close()
			_, gErr := store.Atomic(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
				d.SlotViews["slot"] = &store.SlotView{
					SlotID: "slot", Epoch: 1, Rev: 1, StateBrief: map[string]any{},
					Methods: map[string]model.ActiveMethodGrant{
						"#05|player":    grant,
						"#05|companion": {MethodID: "#05", Actor: "companion", Readiness: "ready"},
						"#06|player":    {MethodID: "#06", Actor: "player", Readiness: "hidden"},
						"#07|player":    {MethodID: "#07", Actor: "player", Readiness: "ready"},
						"#08|player": {MethodID: "#08", Actor: "player", Readiness: "staged",
							Targets: []model.TargetCandidate{{TargetID: "known", Readiness: "staged"}}},
					},
				}
				d.RegisterSession(&store.SessionRecord{
					SessionID: "session", CallerCoreID: "core", State: "active", PlayerOnline: true,
					Scope: model.FrozenScope{SlotID: "slot",
						PermittedMethods: map[string][]string{"#05": {"player"}, "#06": {"player"}, "#08": {"player"}}},
				})
				return true, nil
			})
			if gErr != nil {
				t.Fatal(gErr)
			}
			engine := hub.NewEngine(hub.DefaultConfig(), p, nil, nil, nil)
			context, gErr := engine.HandleContextPull("core", "session")
			if gErr != nil {
				t.Fatal(gErr)
			}
			if len(context.ActiveMethods) != 2 || context.ActiveMethods[0].MethodID != "#05" ||
				context.ActiveMethods[0].Actor != "player" || context.ActiveMethods[1].MethodID != "#08" {
				t.Fatalf("projection changed permission/readiness filtering: %+v", context.ActiveMethods)
			}
			raw, err := json.Marshal(context)
			if err != nil {
				t.Fatal(err)
			}
			if bytes.Contains(raw, []byte(`"targets":null`)) || !bytes.Contains(raw, []byte(`"targets":[]`)) {
				t.Fatalf("projected targetless grant is not an array: %s", raw)
			}
			if targets := context.ActiveMethods[1].Targets; len(targets) != 1 || targets[0].TargetID != "known" {
				t.Fatal("normalization changed an existing candidate")
			}
			_, _ = store.ReadOnly(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
				if (d.SlotViews["slot"].Methods["#05|player"].Targets == nil) != sourceWasNil {
					t.Fatal("projection changed the stored grant")
				}
				return true, nil
			})
		})
	}
}
