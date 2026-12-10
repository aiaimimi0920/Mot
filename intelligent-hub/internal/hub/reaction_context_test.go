package hub_test

import (
	"sync"
	"testing"
	"time"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

const reactionExtension = "org.mot.companion.reaction.v1"
const catalogExtension = "org.g2a.commerce.catalog.v1"

func reactionFixture(t *testing.T, negotiated bool) (*hub.Engine, *store.PersistencePort, *fakeOrigin, string, model.MethodCallQueue) {
	t.Helper()
	e, p, origin, _, q := queueFixture(t, "", "allow", nil)
	exts := []model.ExtensionSpec{{Name: catalogExtension, Required: true}}
	if negotiated {
		exts = append(exts, model.ExtensionSpec{Name: reactionExtension, Required: true})
	}
	auth, gErr := e.HandleSessionAuthorize(model.WireVersion, "core-queue", model.AuthorizeRequest{
		SlotID: "slot-queue", Extensions: exts,
	})
	if gErr != nil {
		t.Fatal(gErr)
	}
	found := false
	for _, name := range auth.NegotiatedExtensions {
		found = found || name == reactionExtension
	}
	if found != negotiated {
		t.Fatalf("unexpected negotiated extensions: %v", auth.NegotiatedExtensions)
	}
	return e, p, origin, auth.SessionID, q
}

func reactionPush(t *testing.T, events <-chan model.EventEnvelope) model.ProjectedContext {
	t.Helper()
	select {
	case event := <-events:
		ctx, ok := event.Payload.(model.ProjectedContext)
		if !ok || event.Event != "context.push" {
			t.Fatalf("unexpected context push: %+v", event)
		}
		return ctx
	case <-time.After(2 * time.Second):
		t.Fatal("missing context push")
		return model.ProjectedContext{}
	}
}

func requireReactionMarker(t *testing.T, ctx model.ProjectedContext, want bool) {
	t.Helper()
	marker, found := ctx.ExtensionsData[reactionExtension]
	if found != want || (want && (len(marker) != 1 || marker["significant_rev"] != ctx.Rev)) {
		t.Fatalf("unexpected reaction marker at rev %d: %+v (want=%v)", ctx.Rev, marker, want)
	}
}

func TestReactionMarkerOnlyOnNegotiatedSignificantPush(t *testing.T) {
	for _, negotiated := range []bool{false, true} {
		name := "not_negotiated"
		if negotiated {
			name = "negotiated"
		}
		t.Run(name, func(t *testing.T) {
			e, p, _, sid, q := reactionFixture(t, negotiated)
			events, unsubscribe := e.PushStream().Subscribe(sid, false)
			defer unsubscribe()
			forged := map[string]map[string]any{
				reactionExtension: {"significant_rev": int64(900), "forged": true},
				catalogExtension:  {"source": "origin"},
			}
			syncFrame := func(rev int64, significant bool) {
				t.Helper()
				if gErr := e.HandleOriginSync(model.OriginSyncFrame{
					SlotID: "slot-queue", Epoch: 1, Rev: rev, Mode: "full",
					SignificantEvent: significant, StateBrief: map[string]any{"rev": rev},
					UpsertedMethods: []model.ActiveMethodGrant{{MethodID: "#01", Actor: "companion", Readiness: "ready"}},
					ExtensionsData:  forged,
				}); gErr != nil {
					t.Fatal(gErr)
				}
			}
			syncFrame(2, true)
			ctx := reactionPush(t, events)
			requireReactionMarker(t, ctx, negotiated)
			if ctx.ExtensionsData[catalogExtension]["source"] != "origin" {
				t.Fatalf("unrelated extension lost: %+v", ctx.ExtensionsData)
			}
			ctx.ExtensionsData[catalogExtension]["source"] = "changed"
			pulled, gErr := e.HandleContextPull("core-queue", sid)
			if gErr != nil {
				t.Fatal(gErr)
			}
			requireReactionMarker(t, pulled, false)
			if pulled.ExtensionsData[catalogExtension]["source"] != "origin" {
				t.Fatal("projection mutated the Origin extension map")
			}
			_, gErr = store.MutateVolatile(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
				view := d.SlotViews["slot-queue"]
				if view.ExtensionsData[reactionExtension]["significant_rev"] != int64(900) ||
					view.ExtensionsData[reactionExtension]["forged"] != true {
					t.Fatal("Hub signal mutated the Origin view")
				}
				d.Sessions[sid].LastContextPushMs = 1
				return true, nil
			})
			if gErr != nil {
				t.Fatal(gErr)
			}
			syncFrame(3, false)
			requireReactionMarker(t, reactionPush(t, events), false)
			if gErr := e.HandleOriginPlayerEvent(model.OriginPlayerEvent{
				SlotID: "slot-queue", Kind: "player_command", Text: "跟上我",
			}); gErr != nil {
				t.Fatal(gErr)
			}
			command := reactionPush(t, events)
			requireReactionMarker(t, command, false)
			if command.PlayerCommand == nil || *command.PlayerCommand != "跟上我" {
				t.Fatalf("player command changed: %+v", command)
			}
			q.BasedOnRev = 3
			receipt, gErr := e.HandleQueueSubmit("core-queue", sid, q)
			if gErr != nil || receipt.QueueState != "completed" || receipt.LatestContext == nil {
				t.Fatalf("queue did not complete: %+v %v", receipt, gErr)
			}
			requireReactionMarker(t, *receipt.LatestContext, false)
			queried, gErr := e.HandleQueueQuery("core-queue", sid, q.QueueID)
			if gErr != nil || queried.LatestContext == nil {
				t.Fatalf("queue query did not project context: %+v %v", queried, gErr)
			}
			requireReactionMarker(t, *queried.LatestContext, false)
		})
	}
}

func TestReactionSignificantPushDuringActiveQueue(t *testing.T) {
	e, p, origin, sid, q := reactionFixture(t, true)
	events, unsubscribe := e.PushStream().Subscribe(sid, false)
	defer unsubscribe()
	started, release := make(chan struct{}), make(chan struct{})
	var once sync.Once
	unblock := func() { once.Do(func() { close(release) }) }
	defer unblock()
	origin.handler = func(req model.OriginExecuteRequest) model.OriginExecuteReply {
		close(started)
		<-release
		return model.OriginExecuteReply{ExecutionID: req.ExecutionID, State: "succeeded"}
	}
	type result struct {
		receipt model.QueueReceipt
		err     *model.G2AError
	}
	done := make(chan result, 1)
	go func() {
		receipt, gErr := e.HandleQueueSubmit("core-queue", sid, q)
		done <- result{receipt, gErr}
	}()
	select {
	case <-started:
	case <-time.After(2 * time.Second):
		t.Fatal("queue did not reach Origin")
	}
	baseRev := int64(1)
	if gErr := e.HandleOriginSync(model.OriginSyncFrame{
		SlotID: "slot-queue", Epoch: 1, Rev: 2, BaseRev: &baseRev, Mode: "delta",
		SignificantEvent: true, StateBrief: map[string]any{"enemy_nearby": true},
	}); gErr != nil {
		t.Fatal(gErr)
	}
	requireReactionMarker(t, reactionPush(t, events), true)
	_, gErr := store.MutateVolatile(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
		sess := d.Sessions[sid]
		if sess.ActiveQueueID == nil || *sess.ActiveQueueID != q.QueueID {
			t.Fatal("significant push interrupted the active queue")
		}
		sess.LastContextPushMs = 1
		return true, nil
	})
	if gErr != nil {
		t.Fatal(gErr)
	}
	baseRev = 2
	if gErr := e.HandleOriginSync(model.OriginSyncFrame{
		SlotID: "slot-queue", Epoch: 1, Rev: 3, BaseRev: &baseRev, Mode: "delta",
		StateBrief: map[string]any{"enemy_nearby": true},
	}); gErr != nil {
		t.Fatal(gErr)
	}
	select {
	case event := <-events:
		t.Fatalf("quiet sync woke an in-flight queue: %+v", event)
	default:
	}
	unblock()
	select {
	case completed := <-done:
		if completed.err != nil || completed.receipt.QueueState != "completed" || completed.receipt.LatestContext == nil {
			t.Fatalf("active queue failed: %+v %v", completed.receipt, completed.err)
		}
		requireReactionMarker(t, *completed.receipt.LatestContext, false)
	case <-time.After(2 * time.Second):
		t.Fatal("queue did not finish")
	}
}
