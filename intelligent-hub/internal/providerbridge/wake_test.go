package providerbridge

import (
	"fmt"
	"net/http"
	"net/http/httptest"
	"reflect"
	"testing"
	"time"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func TestInspectOnlineSlotsDoesNotAliasStore(t *testing.T) {
	p, err := store.NewPersistencePort("")
	if err != nil {
		t.Fatal(err)
	}
	defer p.Close()
	e := hub.NewEngine(hub.DefaultConfig(), p, nil, nil, nil)
	_, _ = store.MutateMemoryOnly(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
		d.Slots["z"] = &store.SlotRecord{SlotID: "z", PlayerOnline: false}
		d.Slots["a"] = &store.SlotRecord{SlotID: "a", PlayerOnline: true}
		return true, nil
	})
	want := []OnlineSlotStatus{{SlotID: "a", PlayerOnline: true}, {SlotID: "z"}}
	got := InspectOnlineSlots(e)
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("got %+v, want %+v", got, want)
	}
	got[0] = OnlineSlotStatus{SlotID: "changed"}
	if again := InspectOnlineSlots(e); !reflect.DeepEqual(again, want) {
		t.Fatalf("mutating snapshot changed stored presence: %+v", again)
	}
	if err := e.OnPlayerPresenceChanged("z", true, 1); err != nil {
		t.Fatal(err)
	}
	if got[1].PlayerOnline || !InspectOnlineSlots(e)[1].PlayerOnline {
		t.Fatal("snapshot inherited presence changes or probe returned stale data")
	}
}

func TestRelayWakesActivitySubscribersAfterQueueAndChat(t *testing.T) {
	ops := make(chan string)
	mux := http.NewServeMux()
	mux.HandleFunc("GET /g2a/v1/relay/down", func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/event-stream")
		fmt.Fprint(w, ": ready\n\n")
		w.(http.Flusher).Flush()
		for {
			select {
			case <-r.Context().Done():
				return
			case op := <-ops:
				fmt.Fprintf(w, "data: {\"tunnel_req_id\":%q,\"body\":{\"operation\":%q}}\n\n", op, op)
				w.(http.Flusher).Flush()
			}
		}
	})
	mux.HandleFunc("POST /g2a/v1/relay/up", func(w http.ResponseWriter, r *http.Request) {
		w.WriteHeader(http.StatusNoContent)
	})
	peer := httptest.NewServer(mux)
	defer peer.Close()
	m := NewManager(nil, http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		fmt.Fprint(w, `{"acceptance":"accepted"}`)
	}))
	defer m.Close()
	wake, unsubscribe := m.SubscribeActivityWake()
	defer unsubscribe()
	if _, err := m.ensureTunnel(peer.URL, "", "test", true); err != nil {
		t.Fatal(err)
	}
	for _, op := range []string{"queue.submit", "chat.send"} {
		select {
		case ops <- op:
		case <-time.After(time.Second):
			t.Fatalf("could not send %s", op)
		}
		select {
		case <-wake:
		case <-time.After(time.Second):
			t.Fatalf("missing activity wake for %s", op)
		}
	}
}
