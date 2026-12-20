package platform

import (
	"math"
	"path/filepath"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/providerbridge"
)

func TestChargeOverflowAndExactIntegerRounding(t *testing.T) {
	for _, tc := range []struct{ base, rate, calls, tokens, want int64 }{
		{3, 10, 3, 750, 17}, {0, 1000, 1, 1<<53 + 1, 1<<53 + 1}, {0, 1000, 1, math.MaxInt64, math.MaxInt64},
		{1, 1000, 1, math.MaxInt64, -1}, {math.MaxInt64, 0, 2, 0, -1}, {0, math.MaxInt64, 1, math.MaxInt64, -1},
		{-1, 0, 1, 0, -1}, {0, -1, 1, 2, -1}, {0, 0, 1, -1, -1}, {0, 0, -1, 0, -1},
	} {
		cost, err := CalculateTurnCost(tc.base, tc.rate, providerbridge.UsageMetrics{BillableCalls: tc.calls, TotalTokens: tc.tokens})
		if (tc.want < 0) != (err != nil) || (err == nil && cost != tc.want) {
			t.Errorf("%+v: %d %v", tc, cost, err)
		}
	}
}

func TestStoreAuthAndBillingLifecycle(t *testing.T) {
	dbPath := filepath.Join(t.TempDir(), "platform.json")
	st, err := OpenStore(dbPath, 20)
	if err != nil {
		t.Fatalf("open store: %v", err)
	}

	user, tok, err := st.Register("PlayerOne", "secret123", "Player One")
	if err != nil {
		t.Fatalf("register: %v", err)
	}
	if user.CreditBalance != 20 {
		t.Fatalf("expected 20 initial credits, got %d", user.CreditBalance)
	}
	if _, ok := st.Authenticate(tok); !ok {
		t.Fatalf("expected token to authenticate")
	}

	_, err = st.UpsertProvider(RegisteredProvider{
		ProviderID:         "prov-1",
		Name:               "Rust Provider",
		BaseURL:            "http://127.0.0.1:19400",
		APIKey:             "secret",
		BaseCreditsPerCall: 5,
		CreditsPer1KTokens: 10,
	})
	if err != nil {
		t.Fatalf("upsert provider: %v", err)
	}

	// 5 + ceil(1200 * 10 / 1000) = 5 + 12 = 17 -> remaining 3
	entry, updated, exhausted, err := st.ChargeUsage(
		user.UserID,
		"prov-1",
		"slot-a",
		"psess-1",
		1,
		providerbridge.UsageMetrics{TotalTokens: 1200, BillableCalls: 1},
		"open chest",
	)
	if err != nil {
		t.Fatalf("charge usage: %v", err)
	}
	if entry.DeltaCredits != -17 || updated.CreditBalance != 3 || exhausted {
		t.Fatalf("unexpected billing outcome: entry=%+v user=%+v exhausted=%v", entry, updated, exhausted)
	}

	// Duplicate seq=1 on same session must be idempotent (0 extra charge)
	_, updatedDup, _, err := st.ChargeUsage(
		user.UserID,
		"prov-1",
		"slot-a",
		"psess-1",
		1,
		providerbridge.UsageMetrics{TotalTokens: 1200, BillableCalls: 1},
		"open chest",
	)
	if err != nil || updatedDup.CreditBalance != 3 {
		t.Fatalf("duplicate seq should not double charge: %+v err=%v", updatedDup, err)
	}

	// Remaining balance 3 < BaseCreditsPerCall 5 -> CheckBalanceForProvider must reject
	if _, _, err := st.CheckBalanceForProvider(user.UserID, "prov-1"); err == nil {
		t.Fatalf("expected insufficient_credits error")
	}
}

func TestProviderChangeDoesNotCarryCredentialsToAnotherOrigin(t *testing.T) {
	s, err := OpenStore("", 10)
	if err != nil {
		t.Fatal(err)
	}
	p := RegisteredProvider{ProviderID: "p", BaseURL: "https://one.example.invalid", APIKey: "test-key"}
	if _, err := s.UpsertProvider(p); err != nil {
		t.Fatal(err)
	}
	p.APIKey = ""
	kept, err := s.UpsertProvider(p)
	if err != nil || !kept.HasAPIKey || kept.APIKey != "" {
		t.Fatal("same endpoint lost its key or exposed it")
	}
	p.BaseURL = "https://two.example.invalid"
	changed, err := s.UpsertProvider(p)
	if err != nil || changed.HasAPIKey {
		t.Fatal("credentials transferred across provider URLs")
	}
	p.BaseCreditsPerCall = -1
	if _, err := s.UpsertProvider(p); err == nil {
		t.Fatal("negative rate accepted")
	}
}

func TestBillingPersistenceFailureCanRetryWithoutDoubleDebit(t *testing.T) {
	root := t.TempDir()
	st, err := OpenStore(filepath.Join(root, "store.json"), 20)
	if err != nil {
		t.Fatal(err)
	}
	user, _, err := st.Register("retry-user", "secret123", "Retry User")
	if err != nil {
		t.Fatal(err)
	}
	goodPath := st.filePath
	st.filePath = filepath.Join(goodPath, "cannot-create-under-file")
	charge := func(seq uint64) (PublicUser, error) {
		_, u, _, err := st.ChargeUsage(user.UserID, "provider", "slot", "session", seq,
			providerbridge.UsageMetrics{BillableCalls: 1}, "")
		return u, err
	}
	if _, err := charge(0); err == nil {
		t.Fatal("unidentified usage must not be charged")
	}
	if current, err := charge(1); err == nil || current.CreditBalance != 20 {
		t.Fatalf("failed save must roll back debit: %+v %v", current, err)
	}
	st.filePath = goodPath
	for i := 0; i < 2; i++ {
		if current, err := charge(1); err != nil || current.CreditBalance != 18 {
			t.Fatalf("retry must debit once: %+v %v", current, err)
		}
	}
	reopened, err := OpenStore(goodPath, 20)
	if err != nil {
		t.Fatal(err)
	}
	debits := 0
	for _, entry := range reopened.ListUserLedger(user.UserID, 10) {
		if entry.Kind == "companion_usage" {
			debits++
		}
	}
	if debits != 1 {
		t.Fatalf("wanted one committed debit, got %d", debits)
	}
}
