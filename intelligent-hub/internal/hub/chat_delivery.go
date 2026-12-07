package hub

import (
	"strings"
	"unicode/utf8"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/jcs"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func (e *Engine) HandleChatSend(callerCoreID, sessionID string, msg model.ChatMessage) *model.G2AError {
	if strings.TrimSpace(msg.MessageID) == "" {
		return model.NewError(model.ErrInvalidArguments, 400, "message_id is required")
	}
	if strings.TrimSpace(msg.Text) == "" || utf8.RuneCountInString(msg.Text) > 4096 {
		return model.NewError(model.ErrInvalidArguments, 400, "chat text must be non-empty and at most 4096 characters")
	}
	if msg.Audience == "" {
		msg.Audience = "player_only"
	}
	if msg.Audience != "player_only" && msg.Audience != "party" && msg.Audience != "public" {
		return model.NewError(model.ErrInvalidArguments, 400, "audience must be player_only, party, or public")
	}
	digest, err := jcs.DigestSHA256("g2a.chat.v1", msg)
	if err != nil {
		return model.NewError(model.ErrInvalidArguments, 400, err.Error())
	}
	execDigest, _ := jcs.DigestSHA256("g2a.chat.execution.v1", []any{sessionID, msg.MessageID})
	key := sessionID + "|" + msg.MessageID
	type chatDispatch struct {
		url string
		req model.OriginExecuteRequest
	}
	disp, gErr := store.Atomic(e.persistence, func(d *store.HubStoreData) (*chatDispatch, *model.G2AError) {
		sess, err := d.GetSessionForCaller(sessionID, callerCoreID)
		if err != nil {
			return nil, err
		}
		if !sess.PlayerOnline || sess.State != "active" || !sess.Scope.AllowChat {
			return nil, model.NewError(model.ErrPermissionDenied, 403, "Chat not authorized or player offline")
		}
		if d.ChatDedup[key] {
			if previous := d.ChatDigests[key]; previous == "" {
				// Legacy receipts did not bind the payload and cannot safely
				// claim delivery of a new request reusing that message_id.
				return nil, model.NewError(model.ErrOutcomeUnknown, 504, "Legacy chat receipt has no payload binding")
			} else if previous != digest {
				return nil, model.NewError(model.ErrConflict, 409, "message_id reused with different chat payload")
			}
			return nil, nil
		}
		if previous, exists := d.ChatPending[key]; exists {
			if previous != digest {
				return nil, model.NewError(model.ErrConflict, 409, "message_id reused with different chat payload")
			}
			return nil, model.NewError(model.ErrOutcomeUnknown, 504, "Chat delivery is unresolved; refusing an unsafe duplicate send")
		}
		if len(d.ChatPending) >= store.MaxChatDedupEntries {
			return nil, model.NewError(model.ErrResourceLimit, 429, "Unresolved chat delivery limit reached")
		}
		slot, view := d.Slots[sess.Scope.SlotID], d.SlotViews[sess.Scope.SlotID]
		if slot == nil || view == nil {
			return nil, model.NewError(model.ErrUnavailable, 503, "Slot view not initialized")
		}
		d.ChatPending[key] = digest
		return &chatDispatch{
			url: slot.OriginExecuteURL,
			req: model.OriginExecuteRequest{
				SlotID: sess.Scope.SlotID, Epoch: view.Epoch, Kind: "deliver_chat",
				ExecutionID: "chat-" + strings.TrimPrefix(execDigest, "sha256:"),
				Args:        map[string]any{"audience": msg.Audience, "text": msg.Text, "ai_provenance": true},
			},
		}, nil
	})
	if gErr != nil || disp == nil {
		return gErr
	}
	reply, gErr := e.originClient.Execute(disp.url, disp.req)
	if gErr != nil {
		return gErr
	}
	if reply.ExecutionID != disp.req.ExecutionID || reply.State != "succeeded" {
		return model.NewError(model.ErrOutcomeUnknown, 504, "Origin did not confirm successful chat delivery")
	}
	_, gErr = store.Atomic(e.persistence, func(d *store.HubStoreData) (struct{}, *model.G2AError) {
		delete(d.ChatPending, key)
		d.RecordChatDedup(key)
		d.ChatDigests[key] = digest
		return struct{}{}, nil
	})
	if gErr != nil {
		return model.NewError(model.ErrOutcomeUnknown, 504, "Chat delivered but settlement could not be persisted")
	}
	return nil
}
