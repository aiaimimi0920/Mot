package providerbridge

import (
	"fmt"
	"net/http"
	"net/http/httptest"
	"reflect"
	"strings"
	"testing"
	"time"
)

func TestDownlinkFramesDispatchOnlyCompleteEvents(t *testing.T) {
	var got []string
	err := scanDownlink(strings.NewReader(": heartbeat\r\ndata: first\r\ndata:  second\r\n\r\ndata: incomplete"), func(frame string) bool {
		got = append(got, frame)
		return true
	})
	if err != nil || !reflect.DeepEqual(got, []string{"first\n second"}) {
		t.Fatalf("frames=%q err=%v", got, err)
	}
}

func TestDownlinkReconnectsAfterEOF(t *testing.T) {
	connections := make(chan struct{}, 2)
	eof := make(chan struct{})
	peer := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/event-stream; charset=utf-8")
		select {
		case connections <- struct{}{}:
		default:
		}
		fmt.Fprint(w, ": heartbeat\n\n")
		w.(http.Flusher).Flush()
		select {
		case <-eof:
		case <-r.Context().Done():
		}
	}))
	defer peer.Close()
	manager := NewManager(nil, nil)
	defer manager.Close()
	if _, err := manager.ensureTunnel(peer.URL, "", "test-hub", true); err != nil {
		t.Fatal(err)
	}
	close(eof)
	for i := 0; i < 2; i++ {
		select {
		case <-connections:
		case <-time.After(3 * time.Second):
			t.Fatal("expected SSE reconnection after EOF")
		}
	}
}

func TestActivityCursorRequiresExplicitAcknowledgement(t *testing.T) {
	var peer = httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method == http.MethodPost {
			fmt.Fprint(w, `{"ok":true,"result":{"provider_session_id":"test","activity_seq":2}}`)
			return
		}
		fmt.Fprint(w, `{"ok":true,"result":{"provider_session_id":"test","latest_seq":2,"activities":[{"seq":2},{"seq":1}]}}`)
	}))
	defer peer.Close()
	m := NewManager(nil, nil)
	m.bindings["slot"] = &SlotBinding{SlotID: "slot", ProviderURL: peer.URL, ProviderSessionID: "test"}
	if receipt, err := m.InvokeSlot("slot", "test", "player_command"); err != nil || receipt.ActivitySeq != 2 {
		t.Fatalf("invoke receipt: got=%v err=%v", receipt, err)
	}
	for i := 0; i < 2; i++ {
		got, bind, err := m.ReadNewActivities("slot")
		if err != nil || len(got) != 2 || got[0].Seq != 1 || bind.LastMeteredSeq != 0 {
			t.Fatalf("uncommitted read %v: got=%v bind=%v err=%v", i, got, bind, err)
		}
	}
	m.AcknowledgeActivity("slot", "test", 1)
	got, _, err := m.ReadNewActivities("slot")
	if err != nil || len(got) != 1 || got[0].Seq != 2 {
		t.Fatalf("after ack: got=%v err=%v", got, err)
	}
}
