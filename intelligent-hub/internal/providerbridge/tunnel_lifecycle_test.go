package providerbridge

import (
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

func holdStream(w http.ResponseWriter, r *http.Request, release <-chan struct{}) {
	w.Header().Set("Content-Type", "text/event-stream")
	fmt.Fprint(w, ": ready\n\n")
	w.(http.Flusher).Flush()
	select {
	case <-release:
	case <-r.Context().Done():
	}
}

func TestReconnectingTunnelMustReceiveNewHeaders(t *testing.T) {
	firstEOF, secondRequest, allowHeaders := make(chan struct{}), make(chan struct{}), make(chan struct{})
	var attempts atomic.Int32
	peer := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch attempts.Add(1) {
		case 1:
			holdStream(w, r, firstEOF)
		case 2:
			close(secondRequest)
			select {
			case <-allowHeaders:
				holdStream(w, r, nil)
			case <-r.Context().Done():
			}
		default:
			t.Error("unexpected extra downlink")
		}
	}))
	defer peer.Close()
	m := NewManager(nil, nil)
	defer m.Close()
	if _, err := m.ensureTunnel(peer.URL, "", "hub", true); err != nil {
		t.Fatal(err)
	}
	close(firstEOF)
	select {
	case <-secondRequest:
	case <-time.After(3 * time.Second):
		t.Fatal("no reconnect after EOF")
	}
	result := make(chan error, 1)
	go func() {
		_, err := m.ensureTunnel(peer.URL, "", "hub", true)
		result <- err
	}()
	select {
	case err := <-result:
		t.Fatalf("reused readiness after EOF before replacement headers: %v", err)
	case <-time.After(150 * time.Millisecond):
	}
	close(allowHeaders)
	select {
	case err := <-result:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("no readiness after replacement headers")
	}
}

func TestRejectedTunnelDoesNotTrapCorrectedCredentials(t *testing.T) {
	var rejected atomic.Int32
	peer := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "Bearer corrected" {
			rejected.Add(1)
			http.Error(w, "secret-body", http.StatusUnauthorized)
			return
		}
		holdStream(w, r, nil)
	}))
	defer peer.Close()
	m := NewManager(nil, nil)
	defer m.Close()
	_, err := m.ensureTunnel(peer.URL, "stale", "hub", true)
	if err == nil || strings.Contains(err.Error(), "stale") || strings.Contains(err.Error(), "secret-body") {
		t.Fatal("missing or unsafe relay rejection")
	}
	if _, err := m.ensureTunnel(peer.URL, "corrected", "hub", true); err != nil {
		t.Fatalf("corrected relay authorization could not connect: %v", err)
	}
	if rejected.Load() != 1 {
		t.Fatalf("invalid credential retried %d times", rejected.Load())
	}
}

func TestTunnelCredentialCannotReplaceAnOpeningOrBoundSlot(t *testing.T) {
	peer := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		holdStream(w, r, nil)
	}))
	defer peer.Close()
	m := NewManager(nil, nil)
	defer m.Close()
	first, err := m.ensureTunnel(peer.URL, "initial", "hub", true)
	if err != nil {
		t.Fatal(err)
	}
	checkConflict := func() {
		t.Helper()
		if _, err := m.ensureTunnel(peer.URL, "changed", "hub", true); err == nil || first.ctx.Err() != nil {
			t.Fatal("foreign credential reused or evicted an owned stream")
		}
	}
	checkConflict()
	m.mu.Lock()
	m.bindings["slot"] = &SlotBinding{ProviderURL: peer.URL, HubID: "hub"}
	m.mu.Unlock()
	m.releaseOpening(first)
	checkConflict()
	m.mu.Lock()
	delete(m.bindings, "slot")
	m.retireUnusedLocked(first)
	m.mu.Unlock()
	if first.ctx.Err() == nil {
		t.Fatal("unowned stream not canceled")
	}
	second, err := m.ensureTunnel(peer.URL, "changed", "hub", true)
	if err != nil {
		t.Fatal(err)
	}
	m.setStreaming(first, false)
	if second == first || second.ctx.Err() != nil {
		t.Fatal("late cleanup affected replacement")
	}
	m.releaseOpening(second)
}

func TestTunnelCloseWakesPendingOpen(t *testing.T) {
	requested := make(chan struct{})
	peer := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		close(requested)
		<-r.Context().Done()
	}))
	defer peer.Close()
	m := NewManager(nil, nil)
	defer m.Close()
	result := make(chan error, 1)
	go func() {
		_, err := m.ensureTunnel(peer.URL, "", "hub", true)
		result <- err
	}()
	select {
	case <-requested:
	case <-time.After(2 * time.Second):
		t.Fatal("missing initial request")
	}
	m.Close()
	select {
	case err := <-result:
		if err == nil || err.Error() != "provider bridge closed" {
			t.Fatalf("unexpected result on close: %v", err)
		}
	case <-time.After(time.Second):
		t.Fatal("pending open still waiting for its full deadline")
	}
}
