package hub_test

import (
	"sync"
	"testing"
	"time"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func TestPlayerCommandProjectsExactBriefMatchesOnly(t *testing.T) {
	p, err := store.NewPersistencePort("")
	if err != nil {
		t.Fatal(err)
	}
	defer p.Close()
	e := hub.NewEngine(hub.DefaultConfig(), p, nil, nil, nil)
	_, gErr := store.Atomic(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
		d.SlotViews["slot"] = &store.SlotView{
			SlotID: "slot", Epoch: 1, Rev: 1,
			StateBrief: map[string]any{
				"active":      map[string]any{"name": "蓝色标记"},
				"status_note": "背景参考",
			},
		}
		d.RegisterSession(&store.SessionRecord{
			SessionID: "session", CallerCoreID: "core", State: "active", PlayerOnline: true,
			Scope: model.FrozenScope{SlotID: "slot"},
		})
		return true, nil
	})
	if gErr != nil {
		t.Fatal(gErr)
	}
	_, gErr = e.HandleOriginColdSync(model.OriginColdSyncPayload{
		SlotID: "slot", Epoch: 1, Mode: "full",
		Slices: map[string]model.ColdCatalogSlice{
			"reference": {Entries: []map[string]any{{"name": "蓝色标记", "description": "当前参考"}}},
			"archive": {Entries: []map[string]any{
				{"name": "蓝色标记附录"}, {"description": "蓝色标记"}, {"name": "背景参考"},
			}},
		},
	})
	if gErr != nil {
		t.Fatal(gErr)
	}
	pulled, gErr := e.HandleContextPull("core", "session")
	if gErr != nil || len(pulled.ColdCatalogIndex) != 2 || pulled.MatchedColdSlices != nil {
		t.Fatalf("ordinary pull exposed cold entries: %+v %v", pulled, gErr)
	}
	events, unsubscribe := e.PushStream().Subscribe("session", false)
	defer unsubscribe()
	for _, command := range []string{" \t ", "请介绍眼前这位"} {
		if gErr := e.HandleOriginPlayerEvent(model.OriginPlayerEvent{
			SlotID: "slot", Kind: "player_command", Text: command,
		}); gErr != nil {
			t.Fatal(gErr)
		}
		select {
		case event := <-events:
			ctx, ok := event.Payload.(model.ProjectedContext)
			if event.Event != "context.push" || !ok {
				t.Fatalf("wrong event: %+v", event)
			}
			if command == " \t " {
				if ctx.MatchedColdSlices != nil {
					t.Fatalf("blank command exposed cold entries: %+v", ctx)
				}
				continue
			}
			rows := ctx.MatchedColdSlices["reference"].Entries
			if len(ctx.MatchedColdSlices) != 1 || len(rows) != 1 || rows[0]["name"] != "蓝色标记" {
				t.Fatalf("expected the current entity only in the first push: %+v", ctx.MatchedColdSlices)
			}
			if len(ctx.StateBrief) != 2 || ctx.StateBrief["active"].(map[string]any)["name"] != "蓝色标记" {
				t.Fatalf("prefilter modified state_brief: %+v", ctx.StateBrief)
			}
		case <-time.After(2 * time.Second):
			t.Fatal("missing player command push")
		}
	}
}

func TestEmergencyStopPushesToActiveSessionsBeforeWaitingForOrigin(t *testing.T) {
	p, err := store.NewPersistencePort("")
	if err != nil {
		t.Fatal(err)
	}
	defer p.Close()
	started := make(chan model.OriginExecuteRequest, 1)
	release := make(chan struct{})
	var once sync.Once
	unblock := func() { once.Do(func() { close(release) }) }
	defer unblock()
	origin := &fakeOrigin{handler: func(req model.OriginExecuteRequest) model.OriginExecuteReply {
		started <- req
		<-release
		return model.OriginExecuteReply{ExecutionID: req.ExecutionID, State: "cancelled"}
	}}
	e := hub.NewEngine(hub.DefaultConfig(), p, origin, nil, nil)
	qid, execID := "queue", "in-flight"
	_, gErr := store.Atomic(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
		d.Slots["slot"] = &store.SlotRecord{OriginExecuteURL: "mem://origin"}
		d.SlotViews["slot"] = &store.SlotView{SlotID: "slot", Epoch: 2}
		for _, session := range []*store.SessionRecord{
			{SessionID: "running", State: "active", PlayerOnline: true, Scope: model.FrozenScope{SlotID: "slot"}, ActiveQueueID: &qid},
			{SessionID: "thinking", State: "active", PlayerOnline: true, Scope: model.FrozenScope{SlotID: "slot"}},
			{SessionID: "closed", State: "closed", PlayerOnline: true, Scope: model.FrozenScope{SlotID: "slot"}},
			{SessionID: "other-slot", State: "active", PlayerOnline: true, Scope: model.FrozenScope{SlotID: "elsewhere"}},
		} {
			d.RegisterSession(session)
		}
		d.Queues[store.QueueKey("running", qid)] = &store.QueueLedgerRecord{
			SessionID: "running", QueueID: qid, State: "running", CurrentExecutionID: &execID,
			StepReceipts: []model.StepReceipt{{StepIndex: 0, State: "executing"}},
		}
		return true, nil
	})
	if gErr != nil {
		t.Fatal(gErr)
	}
	streams := make(map[string]chan model.EventEnvelope)
	for _, sid := range []string{"running", "thinking", "closed", "other-slot"} {
		ch, unsubscribe := e.PushStream().Subscribe(sid, false)
		defer unsubscribe()
		streams[sid] = ch
	}
	done := make(chan *model.G2AError, 1)
	go func() {
		done <- e.HandleOriginPlayerEvent(model.OriginPlayerEvent{SlotID: "slot", Kind: "emergency_stop"})
	}()
	select {
	case req := <-started:
		if req.Kind != "cancel" || req.ExecutionID != execID || req.Epoch != 2 {
			t.Fatalf("wrong Origin cancellation: %+v", req)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("missing Origin cancellation")
	}
	for _, sid := range []string{"running", "thinking"} {
		select {
		case event := <-streams[sid]:
			payload, ok := event.Payload.(map[string]any)
			if event.Event != "execution.stopped" || event.SessionID != sid || !ok ||
				payload["slot_id"] != "slot" || payload["reason"] != "emergency_stop" {
				t.Fatalf("wrong stop event for %s: %+v", sid, event)
			}
		default:
			t.Fatalf("stop event for %s was not published before Origin RPC", sid)
		}
	}
	for _, sid := range []string{"closed", "other-slot"} {
		select {
		case event := <-streams[sid]:
			t.Fatalf("unexpected stop event for %s: %+v", sid, event)
		default:
		}
	}
	_, gErr = store.ReadOnly(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
		row := d.Queues[store.QueueKey("running", qid)]
		if row.State != "cancelled" || row.CurrentExecutionID != nil ||
			row.StepReceipts[0].State != "cancelled" || d.Sessions["running"].ActiveQueueID != nil {
			t.Errorf("queue not fenced before notification: %+v", row)
		}
		return true, nil
	})
	if gErr != nil {
		t.Fatal(gErr)
	}
	unblock()
	select {
	case gErr := <-done:
		if gErr != nil {
			t.Fatal(gErr)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("emergency_stop did not return after Origin cancelled")
	}
}
