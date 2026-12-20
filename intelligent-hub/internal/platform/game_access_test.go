package platform

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"sync/atomic"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/jcs"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/providerbridge"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func TestAccountIsolationAndMeteringRecovery(t *testing.T) {
	p, err := store.NewPersistencePort("")
	if err != nil {
		t.Fatal(err)
	}
	defer p.Close()
	engine := hub.NewEngine(hub.DefaultConfig(), p, nil, nil, nil)
	billing, err := OpenStore("", 20)
	if err != nil {
		t.Fatal(err)
	}
	alice, token, err := billing.Register("alice", "fixture-password", "Alice")
	if err != nil {
		t.Fatal(err)
	}
	caps := []model.CapabilityEntry{}
	digest, err := jcs.DigestSHA256("g2a.cap.v1", caps)
	if err != nil {
		t.Fatal(err)
	}
	if e := engine.HandleOriginCapabilities(model.OriginCapabilitiesPayload{
		SlotID: "private-slot", RoleKind: "companion", BillingMode: "player_metered",
		Capabilities: caps, CapabilityTableDigest: digest,
	}); e != nil {
		t.Fatal(e)
	}
	var opens, pauses atomic.Int32
	var recovered atomic.Bool
	mux := http.NewServeMux()
	mux.HandleFunc("GET /g2a/v1/relay/down", func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/event-stream")
		fmt.Fprint(w, ": ready\n\n")
		w.(http.Flusher).Flush()
		<-r.Context().Done()
	})
	mux.HandleFunc("POST /mot/v1/sessions", func(w http.ResponseWriter, r *http.Request) {
		opens.Add(1)
		var req map[string]any
		if json.NewDecoder(r.Body).Decode(&req) != nil || req["allow_proactive"] != false {
			t.Error("missing explicit paid policy")
		}
		_, _ = store.MutateMemoryOnly(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
			d.Sessions["game"] = &store.SessionRecord{SessionID: "game", State: "active", PlayerOnline: true,
				Scope: model.FrozenScope{SlotID: "private-slot", CapabilityTableDigest: digest}}
			d.AppendAudit(1, "test", "private-slot", "game", "queue", "private-audit")
			for _, id := range []string{"standard", "native"} {
				d.Queues[store.QueueKey("game", id)] = &store.QueueLedgerRecord{
					SessionID: "game", QueueID: id, QueueDigest: "hash", Fingerprint: "fp",
					RequiresRealMoneyUI: id == "native", State: "awaiting_confirmation",
				}
			}
			return true, nil
		})
		fmt.Fprintf(w, `{"ok":true,"session":{"provider_session_id":"ps","g2a_session_id":"game","tenant_id":%q,"slot_id":"private-slot","state":"active","proactive_enabled":false,"latest_activity_seq":3}}`, alice.UserID)
	})
	mux.HandleFunc("DELETE /mot/v1/sessions/ps", func(w http.ResponseWriter, r *http.Request) { fmt.Fprint(w, `{"ok":true}`) })
	mux.HandleFunc("POST /mot/v1/sessions/ps/state", func(w http.ResponseWriter, r *http.Request) {
		if pauses.Add(1) == 1 {
			fmt.Fprint(w, `{"ok":true}`)
			return
		}
		fmt.Fprintf(w, `{"ok":true,"session":{"provider_session_id":"ps","g2a_session_id":"game","tenant_id":%q,"slot_id":"private-slot","state":"suspended"}}`, alice.UserID)
	})
	mux.HandleFunc("GET /mot/v1/sessions/ps/activity", func(w http.ResponseWriter, r *http.Request) {
		rows := []providerbridge.ActivityRecord{
			{Seq: 3, GoalStatus: "superseded", Usage: providerbridge.UsageMetrics{BillableCalls: 1}},
			{Seq: 2, GoalStatus: "superseded"},
		}
		if recovered.Load() {
			rows = append(rows, providerbridge.ActivityRecord{Seq: 1, GoalStatus: "completed", Usage: providerbridge.UsageMetrics{BillableCalls: 2}})
		}
		_ = json.NewEncoder(w).Encode(map[string]any{"ok": true, "result": map[string]any{
			"provider_session_id": "ps", "tenant_id": alice.UserID, "latest_seq": 3, "activities": rows,
		}})
	})
	peer := httptest.NewServer(mux)
	defer peer.Close()
	bridge := providerbridge.NewManager(engine, nil)
	defer bridge.Close()
	if _, err := billing.UpsertProvider(RegisteredProvider{ProviderID: "fixture", BaseURL: peer.URL, BaseCreditsPerCall: 3}); err != nil {
		t.Fatal(err)
	}
	gw := NewGateway(engine, bridge, billing, "", "", "hub")
	handler := gw.Handler()
	call := func(auth, path, body string) *httptest.ResponseRecorder {
		out := httptest.NewRecorder()
		req := httptest.NewRequest(http.MethodPost, "/api/v1/games/"+path, strings.NewReader(body))
		req.Header.Set("Authorization", "Bearer "+auth)
		handler.ServeHTTP(out, req)
		return out
	}
	const bind = `{"slot_id":"private-slot","provider_id":"fixture"}`
	var wg sync.WaitGroup
	for range 8 {
		wg.Add(1)
		go func() {
			defer wg.Done()
			if res := call(token, "bind", bind); res.Code != 200 {
				t.Errorf("bind: %d %s", res.Code, res.Body)
			}
		}()
	}
	wg.Wait()
	if opens.Load() != 1 {
		t.Fatalf("racing binds opened %d sessions", opens.Load())
	}
	for _, id := range []string{"standard", "native"} {
		engine.Consent().RegisterQueuePrompt(hub.PendingQueuePrompt{
			SessionID: "game", QueueID: id, QueueDigest: "hash", Fingerprint: "fp", RequireNativeRealMoneyUI: id == "native",
		})
	}
	_, other, err := billing.Register("bob", "fixture-password", "Bob")
	if err != nil {
		t.Fatal(err)
	}
	decision := func(id string) string {
		return fmt.Sprintf(`{"session_id":"game","queue_id":%q,"queue_digest":"hash","fingerprint":"fp","approved":true}`, id)
	}
	const invoke = `{"slot_id":"private-slot","provider_session_id":"ps","request_id":"0123456789abcdef0123456789abcdef","command":"看看"}`
	for path, body := range map[string]string{"bind": bind, "invoke": invoke, "unbind": bind, "decide-queue": decision("standard")} {
		if res := call(other, path, body); res.Code != 403 {
			t.Fatalf("%s: %d %s", path, res.Code, res.Body)
		}
	}
	foreign := call(other, "summary", "").Body.String()
	own := call(token, "summary", "").Body.String()
	for _, marker := range []string{"private-slot", "private-audit", "standard"} {
		if strings.Contains(foreign, marker) || !strings.Contains(own, marker) {
			t.Fatalf("wrong access for %s", marker)
		}
	}
	if strings.Contains(own, `"queue_id":"native"`) {
		t.Fatal("native prompt leaked to web UI")
	}
	if call(token, "decide-queue", decision("native")).Code != 403 || call(token, "decide-queue", decision("standard")).Code != 200 {
		t.Fatal("native vs ordinary prompt not enforced")
	}
	for _, state := range []string{"active", "suspended"} {
		gw.runMeteringPass()
		b, _ := bridge.GetBinding("private-slot")
		if b.LastMeteredSeq != 0 || b.MeteringError != "activity_sequence_gap" || b.State != state || len(billing.ListUserLedger(alice.UserID, 10)) != 1 {
			t.Fatalf("unexpected state during gap: %s %d %s", b.State, b.LastMeteredSeq, b.MeteringError)
		}
		if call(token, "invoke", invoke).Code != 409 {
			t.Fatal("manual invoke bypassed metering gap")
		}
	}
	recovered.Store(true)
	gw.runMeteringPass()
	gw.runMeteringPass()
	b, _ := bridge.GetBinding("private-slot")
	ledger := billing.ListUserLedger(alice.UserID, 10)
	if b.MeteringError != "" || b.LastMeteredSeq != 3 || b.State != "suspended" || len(ledger) != 3 ||
		ledger[0].DeltaCredits != -3 || ledger[1].DeltaCredits != -6 || ledger[0].BalanceAfter != 11 {
		t.Fatalf("reconciled wrong charges: %+v", ledger)
	}
	entry, _, _, err := billing.charge(alice.UserID, "fixture", "private-slot", "ps", 1, providerbridge.UsageMetrics{BillableCalls: 2}, "", true)
	if err != nil || entry != ledger[1] {
		t.Fatal("duplicate synchronous result lost original bill")
	}
}
