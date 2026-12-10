package platform

import (
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/providerbridge"
)

func BenchmarkPlatformListLedger(b *testing.B) {
	s, _ := OpenStore("", 0)
	s.data.Ledger = make([]BillingEntry, 4096)
	for i := range s.data.Ledger {
		s.data.Ledger[i] = BillingEntry{UserID: "other"}
		if i%3 == 0 {
			s.data.Ledger[i] = BillingEntry{UserID: "user", ActivitySeq: uint64(i)}
		}
	}
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		page := s.ListUserLedger("user", 50)
		if len(page) != 50 || page[0].ActivitySeq != 4095 {
			b.Fatal("unexpected page")
		}
	}
}

func BenchmarkPlatformChargeUsage(b *testing.B) {
	s, _ := OpenStore("", 0)
	s.data.Users["user"] = &UserAccount{UserID: "user", CreditBalance: 1000000000}
	const batch = 256
	s.data.Ledger = make([]BillingEntry, 0, batch)
	s.data.BilledTurns = make(map[string]bool, batch)
	usage := providerbridge.UsageMetrics{PromptTokens: 800, CompletionTokens: 100, TotalTokens: 900}
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		if i%batch == 0 {
			clear(s.data.BilledTurns)
			s.data.Ledger = s.data.Ledger[:0]
		}
		entry, _, _, err := s.ChargeUsage("user", "provider", "slot", "session", uint64(i+1), usage, "bench")
		if err != nil || entry.ActivitySeq != uint64(i+1) {
			b.Fatalf("unexpected charge: %v", err)
		}
	}
}
