package platform

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/jcs"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/providerbridge"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func TestMeteringWorkerAttachesOnPresenceWake(t *testing.T) {
	persistence, err := store.NewPersistencePort("")
	if err != nil {
		t.Fatal(err)
	}
	defer persistence.Close()
	engine := hub.NewEngine(hub.DefaultConfig(), persistence, nil, nil, nil)
	billing, err := OpenStore("", 20)
	if err != nil {
		t.Fatal(err)
	}
	user, _, err := billing.Register("fixture", "password123", "Fixture")
	if err != nil {
		t.Fatal(err)
	}
	tenantID := user.UserID
	startupScanned := make(chan struct{}, 1)
	mux := http.NewServeMux()
	mux.HandleFunc("GET /g2a/v1/relay/down", func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/event-stream")
		fmt.Fprint(w, ": ready\n\n")
		w.(http.Flusher).Flush()
		<-r.Context().Done()
	})
	mux.HandleFunc("POST /mot/v1/sessions", func(w http.ResponseWriter, r *http.Request) {
		var req struct {
			SlotID string `json:"slot_id"`
		}
		if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)
			return
		}
		_, _ = store.MutateMemoryOnly(persistence, func(d *store.HubStoreData) (bool, *model.G2AError) {
			d.Sessions[req.SlotID] = &store.SessionRecord{
				SessionID: req.SlotID, State: "active", PlayerOnline: true,
				Scope: model.FrozenScope{SlotID: req.SlotID, CapabilityTableDigest: d.Slots[req.SlotID].CapabilityTableDigest},
			}
			return true, nil
		})
		fmt.Fprintf(w, `{"ok":true,"session":{"provider_session_id":%q,"g2a_session_id":%q,"state":"active","tenant_id":%q,"slot_id":%q,"proactive_enabled":false}}`, req.SlotID, req.SlotID, tenantID, req.SlotID)
	})
	mux.HandleFunc("DELETE /mot/v1/sessions/{id}", func(w http.ResponseWriter, r *http.Request) {
		fmt.Fprint(w, `{"ok":true}`)
	})
	mux.HandleFunc("GET /mot/v1/sessions/{id}/activity", func(w http.ResponseWriter, r *http.Request) {
		fmt.Fprintf(w, `{"ok":true,"result":{"provider_session_id":%q,"tenant_id":%q,"latest_seq":0,"activities":[]}}`, r.PathValue("id"), tenantID)
		if r.PathValue("id") == "startup" {
			select {
			case startupScanned <- struct{}{}:
			default:
			}
		}
	})
	peer := httptest.NewServer(mux)
	defer peer.Close()
	manager := providerbridge.NewManager(engine, nil)
	defer manager.Close()
	if _, err := billing.UpsertProvider(RegisteredProvider{ProviderID: "fixture", Name: "Fixture", BaseURL: peer.URL}); err != nil {
		t.Fatal(err)
	}
	caps := []model.CapabilityEntry{}
	digest, err := jcs.DigestSHA256("g2a.cap.v1", caps)
	if err != nil {
		t.Fatal(err)
	}
	for _, slot := range []string{"startup", "newly-online"} {
		if err := engine.HandleOriginCapabilities(model.OriginCapabilitiesPayload{
			SlotID: slot, RoleKind: "companion", BillingMode: "player_metered",
			Capabilities: caps, CapabilityTableDigest: digest,
		}); err != nil {
			t.Fatal(err)
		}
	}
	if err := engine.OnPlayerPresenceChanged("newly-online", false, 0); err != nil {
		t.Fatal(err)
	}

	stop := make(chan struct{})
	defer close(stop)
	NewGateway(engine, manager, billing, "", "", "").StartMeteringWorker(stop)
	select {
	case <-startupScanned:
	case <-time.After(750 * time.Millisecond):
		t.Fatal("startup scan did not bind and drain the existing slot before the fallback tick")
	}
	if _, ok := manager.GetBinding("newly-online"); ok {
		t.Fatal("offline slot was attached")
	}
	start := time.Now()
	if err := engine.OnPlayerPresenceChanged("newly-online", true, 1); err != nil {
		t.Fatal(err)
	}
	const budget = 80 * time.Millisecond
	poll := time.NewTicker(time.Millisecond)
	defer poll.Stop()
	for {
		elapsed := time.Since(start)
		if elapsed >= budget {
			t.Fatalf("newly online slot did not bind in %v", budget)
		}
		if binding, ok := manager.GetBinding("newly-online"); ok {
			if binding.G2ASessionID != "newly-online" {
				t.Fatalf("unexpected binding: %+v", binding)
			}
			t.Logf("presence commit through observable local binding: %v", elapsed)
			break
		}
		<-poll.C
	}
}
