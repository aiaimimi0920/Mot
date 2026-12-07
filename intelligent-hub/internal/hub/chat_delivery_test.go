package hub_test

import (
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

type unknownChatOrigin struct{ calls int }

func (o *unknownChatOrigin) Execute(_ string, req model.OriginExecuteRequest) (model.OriginExecuteReply, *model.G2AError) {
	o.calls++
	return model.OriginExecuteReply{}, model.NewError(model.ErrOutcomeUnknown, 504, "lost response")
}

func allowChat(t *testing.T, p *store.PersistencePort, sid string) {
	t.Helper()
	_, err := store.Atomic(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
		d.Sessions[sid].Scope.AllowChat = true
		return true, nil
	})
	if err != nil {
		t.Fatal(err)
	}
}

func TestUnresolvedChatNeverReportsDeliveredOrBlindlyRetries(t *testing.T) {
	_, p, _, sid, _ := queueFixture(t, "", "allow", nil)
	allowChat(t, p, sid)
	origin := &unknownChatOrigin{}
	eng := hub.NewEngine(hub.DefaultConfig(), p, origin, nil, nil)
	msg := model.ChatMessage{MessageID: "message", Text: "hello"}
	for i := 0; i < 2; i++ {
		if err := eng.HandleChatSend("core-queue", sid, msg); err == nil || err.Code != model.ErrOutcomeUnknown {
			t.Fatalf("unresolved chat reported success: %v", err)
		}
	}
	if origin.calls != 1 {
		t.Fatalf("unresolved chat retried Origin unsafely: %d", origin.calls)
	}
	msg.Text = "different"
	if err := eng.HandleChatSend("core-queue", sid, msg); err == nil || err.Code != model.ErrConflict {
		t.Fatalf("message_id collision accepted: %v", err)
	}
}

func TestChatExecutionIDsAreSessionBoundAndOnlySuccessDeduplicates(t *testing.T) {
	eng, p, origin, sid, _ := queueFixture(t, "", "allow", nil)
	allowChat(t, p, sid)
	second, err := eng.HandleSessionAuthorize(model.WireVersion, "other-core", model.AuthorizeRequest{
		SlotID: "slot-queue", RequestedScope: model.RequestedScopeSpec{AllowChat: true},
	})
	if err != nil {
		t.Fatal(err)
	}
	msg := model.ChatMessage{MessageID: "message", Text: "hello"}
	for i := 0; i < 2; i++ {
		if err := eng.HandleChatSend("core-queue", sid, msg); err != nil {
			t.Fatal(err)
		}
	}
	changed := msg
	changed.Text = "different payload"
	if err := eng.HandleChatSend("core-queue", sid, changed); err == nil || err.Code != model.ErrConflict {
		t.Fatalf("settled message_id collision accepted: %v", err)
	}
	if err := eng.HandleChatSend("other-core", second.SessionID, msg); err != nil {
		t.Fatal(err)
	}
	if len(origin.calls) != 2 || origin.calls[0].ExecutionID == origin.calls[1].ExecutionID {
		t.Fatalf("successful dedup/session-bound execution IDs violated: %+v", origin.calls)
	}
	origin.handler = func(req model.OriginExecuteRequest) model.OriginExecuteReply {
		return model.OriginExecuteReply{ExecutionID: req.ExecutionID, State: "failed"}
	}
	msg.MessageID = "failed-message"
	if err := eng.HandleChatSend("core-queue", sid, msg); err == nil {
		t.Fatal("failed Origin chat reply reported delivered")
	}
}
