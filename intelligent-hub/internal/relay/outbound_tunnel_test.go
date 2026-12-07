package relay

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"sync"
	"testing"
	"time"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func TestRejectedSessionEchoNeverCreatesRelaySubscription(t *testing.T) {
	up := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { w.WriteHeader(200) }))
	defer up.Close()
	p, err := store.NewPersistencePort("")
	if err != nil {
		t.Fatal(err)
	}
	defer p.Close()
	eng := hub.NewEngine(hub.DefaultConfig(), p, nil, nil, nil)
	sid := "victim-session"
	core := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.WriteHeader(http.StatusForbidden)
		_ = json.NewEncoder(w).Encode(model.ReplyEnvelope{
			SessionID: &sid, Acceptance: model.AcceptanceNotAccepted,
			Error: model.NewError(model.ErrPermissionDenied, 403, "different principal"),
		})
	})
	tunnel := NewOutboundCloudTunnel(up.URL, "hub", "", core, eng)
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	frame, _ := json.Marshal(DownlinkRequestFrame{TunnelReqID: "request", CoreBearer: "attacker", Body: json.RawMessage(`{}`)})
	tunnel.handleDownlinkFrame(ctx, string(frame))
	tunnel.subMu.Lock()
	count := len(tunnel.subscribedSessions)
	tunnel.subMu.Unlock()
	if count != 0 {
		t.Fatal("rejected session_id echo leaked victim event stream")
	}
}

func TestUplinkNonSuccessDoesNotAcknowledgeOrSkipEvent(t *testing.T) {
	var mu sync.Mutex
	var ids []string
	firstAttempt := make(chan struct{})
	up := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		var frame UplinkFrame
		if err := json.NewDecoder(r.Body).Decode(&frame); err != nil {
			t.Error(err)
			return
		}
		mu.Lock()
		ids = append(ids, frame.Event.EventID)
		n := len(ids)
		mu.Unlock()
		if n == 1 {
			close(firstAttempt)
			w.WriteHeader(http.StatusServiceUnavailable)
			return
		}
		w.WriteHeader(http.StatusNoContent)
	}))
	defer up.Close()
	p, _ := store.NewPersistencePort("")
	defer p.Close()
	eng := hub.NewEngine(hub.DefaultConfig(), p, nil, nil, nil)
	tunnel := NewOutboundCloudTunnel(up.URL, "hub", "", nil, eng)
	eng.PushStream().PushEvent("s", "context.push", map[string]any{"first": true})
	eng.PushStream().PushEvent("s", "session.closed", map[string]any{})
	// Force replay of preexisting events to avoid timing-dependent subscription.
	tunnel.lastForwardedEvID["s"] = "missing-cursor"
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	done := make(chan struct{})
	go func() { tunnel.forwardSessionEventsUplink(ctx, "s"); close(done) }()
	select {
	case <-firstAttempt:
	case <-ctx.Done():
		t.Fatal("no first event attempt")
	}
	tunnel.subMu.Lock()
	cursor := tunnel.lastForwardedEvID["s"]
	tunnel.subMu.Unlock()
	if cursor != "missing-cursor" {
		t.Fatalf("failed HTTP response advanced cursor: %q", cursor)
	}
	select {
	case <-done:
	case <-ctx.Done():
		t.Fatal("event retry failed to complete")
	}
	mu.Lock()
	defer mu.Unlock()
	if len(ids) != 3 || ids[0] != ids[1] || ids[1] == ids[2] {
		t.Fatalf("events were skipped/reordered after failed uplink: %v", ids)
	}
}
