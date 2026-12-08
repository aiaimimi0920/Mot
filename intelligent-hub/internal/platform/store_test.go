package platform

import (
	"path/filepath"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/providerbridge"
)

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
