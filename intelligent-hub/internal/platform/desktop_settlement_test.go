package platform

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"sync"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/providerbridge"
)

func TestDesktopLostConfirmationReconcilesAgainstOriginalTariff(t *testing.T) {
	var mu sync.Mutex
	key := strings.Repeat("a", 64)
	original := providerbridge.DesktopCharge{UserID: "u", ProviderID: "mot-local", SlotID: "old-game", SessionID: "psess-old",
		Seq: 2, Prompt: 210, Completion: 40, Total: 250, Calls: 2, Base: 3, PerThousand: 10}
	page := []providerbridge.DesktopCharge{original}
	attempts := 0
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		mu.Lock()
		defer mu.Unlock()
		if r.Header.Get("Authorization") != "Bearer "+key || r.URL.Path != "/mot/v1/desktop/charges" {
			t.Error("invalid settlement request")
			w.WriteHeader(401)
			return
		}
		if r.Method == "GET" {
			writeJSON(w, 200, map[string]any{"ok": true, "owner": "u", "charges": page})
			return
		}
		var items []providerbridge.DesktopCharge
		if json.NewDecoder(r.Body).Decode(&items) != nil || len(items) != 1 || items[0] != original {
			t.Error("ack did not match original charge")
			w.WriteHeader(400)
			return
		}
		attempts++
		if attempts == 1 {
			w.WriteHeader(503)
			return
		}
		page = []providerbridge.DesktopCharge{}
		writeJSON(w, 200, map[string]any{"ok": true, "acknowledged": 1})
	}))
	defer server.Close()
	file := filepath.Join(t.TempDir(), "accounts.json")
	bridge := providerbridge.NewManager(nil, nil)
	defer bridge.Close()
	open := func() *Gateway {
		s, err := OpenStore(file, 50)
		if err != nil {
			t.Fatal(err)
		}
		if _, ok := s.GetUser("u"); !ok {
			seedDesktopGrant(s)
		}
		if err := s.StartDesktopSession(&RegisteredProvider{Online: true, ProviderID: "mot-local", BaseURL: server.URL,
			APIKey: key, BaseCreditsPerCall: 20, CreditsPer1KTokens: 100}); err != nil {
			t.Fatal(err)
		}
		g := NewGateway(nil, bridge, s, "", "", "")
		if err := g.ConfigureOperator("u"); err != nil {
			t.Fatal(err)
		}
		return g
	}
	if err := open().RecoverDesktopCharges(); err == nil {
		t.Fatal("ack failure reported as success")
	}
	s := open().store
	rows := s.ListUserLedger("u", 5)
	if len(rows) != 2 || rows[0].DeltaCredits != -9 || rows[0].BalanceAfter != 41 || rows[1].Kind != "signup_grant" {
		t.Fatal("did not aggregate once at the original rate")
	}
	mu.Lock()
	page[0].Calls++
	mu.Unlock()
	if err := open().RecoverDesktopCharges(); err == nil {
		t.Fatal("conflicting receipt accepted")
	}
	mu.Lock()
	page[0] = original
	mu.Unlock()
	g := open()
	if err := g.RecoverDesktopCharges(); err != nil {
		t.Fatal(err)
	}
	after := g.store.ListUserLedger("u", 5)
	if len(after) != 2 || after[0] != rows[0] || after[1] != rows[1] {
		t.Fatal("duplicate charge or lost receipt")
	}
	mu.Lock()
	defer mu.Unlock()
	if attempts != 2 || len(page) != 0 {
		t.Fatal("wrong billing queue after confirmation")
	}
}

func seedDesktopGrant(s *Store) {
	s.data.Users["u"] = &UserAccount{UserID: "u", CreditBalance: 50, TotalRecharged: 50}
	s.data.Ledger = []BillingEntry{{Kind: "signup_grant", UserID: "u", EntryID: "grant", DeltaCredits: 50, BalanceAfter: 50}}
}

func TestDesktopRejectsInconsistentDedupLedger(t *testing.T) {
	s, _ := OpenStore("", 50)
	seedDesktopGrant(s)
	s.data.Ledger = append(s.data.Ledger, BillingEntry{Kind: "companion_usage", SessionID: "psess-x",
		SlotID: "game", ProviderID: "mot-local", ActivitySeq: 1, UserID: "u", EntryID: "paid", BalanceAfter: 50})
	if s.StartDesktopSession(nil) == nil {
		t.Fatal("missing dedup identity accepted")
	}
	s.data.BilledTurns["psess-x|1"] = true
	s.data.Ledger = append(s.data.Ledger, s.data.Ledger[1])
	if s.StartDesktopSession(nil) == nil {
		t.Fatal("duplicate charge accepted")
	}
}

func TestDesktopRejectsInconsistentAmountsBeforeRecovery(t *testing.T) {
	for name, alter := range map[string]func(*UserAccount, *BillingEntry){
		"wrong_balance":   func(u *UserAccount, _ *BillingEntry) { u.CreditBalance++ },
		"wrong_consumed":  func(u *UserAccount, _ *BillingEntry) { u.TotalConsumed-- },
		"wrong_recharged": func(u *UserAccount, _ *BillingEntry) { u.TotalRecharged-- },
		"reused_entry":    func(_ *UserAccount, e *BillingEntry) { e.EntryID = "grant" },
		"broken_chain":    func(_ *UserAccount, e *BillingEntry) { e.BalanceAfter++ },
		"changed_rate":    func(_ *UserAccount, e *BillingEntry) { e.BaseRate++ },
		"changed_usage":   func(_ *UserAccount, e *BillingEntry) { e.TotalTokens += 1000 },
		"negative_tokens": func(_ *UserAccount, e *BillingEntry) { e.TotalTokens = -1 },
		"overcharge": func(u *UserAccount, e *BillingEntry) {
			e.DeltaCredits--
			e.BalanceAfter--
			u.CreditBalance--
			u.TotalConsumed++
		},
		"old_desktop": func(_ *UserAccount, e *BillingEntry) {
			e.BaseRate, e.TokenRate, e.BillableCalls = 0, 0, 0
		},
		"capped": func(_ *UserAccount, _ *BillingEntry) {},
	} {
		t.Run(name, func(t *testing.T) {
			s, _ := OpenStore("", 50)
			seedDesktopGrant(s)
			usage := providerbridge.UsageMetrics{TotalTokens: 250, BillableCalls: 1}
			if name == "capped" {
				usage.TotalTokens = 50000
			}
			if _, _, _, err := s.ChargeUsage("u", "mot-local", "game", "psess-x", 1, usage, ""); err != nil {
				t.Fatal(err)
			}
			alter(s.data.Users["u"], &s.data.Ledger[1])
			valid := name == "old_desktop" || name == "capped"
			if err := s.StartDesktopSession(nil); (err == nil) != valid {
				t.Fatalf("want valid=%t, got %v", valid, err)
			}
		})
	}
}
