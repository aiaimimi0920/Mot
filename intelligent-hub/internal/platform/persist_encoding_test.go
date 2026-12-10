package platform

import (
	"bytes"
	"encoding/json"
	"math"
	"os"
	"path/filepath"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/providerbridge"
)

func TestLedgerEncodingAndDedupKeyStayCompatible(t *testing.T) {
	path := filepath.Join(t.TempDir(), "ledger.json")
	s, err := OpenStore(path, 0)
	if err != nil {
		t.Fatal(err)
	}
	s.data.Users["user"] = &UserAccount{UserID: "user", CreditBalance: 20}
	check := func() {
		t.Helper()
		want, err := json.MarshalIndent(s.data, "", "  ")
		if err != nil {
			t.Fatal(err)
		}
		got, err := os.ReadFile(path)
		if err != nil || !bytes.Equal(got, want) {
			t.Fatalf("persisted encoding differs from MarshalIndent: %v", err)
		}
	}
	for _, seq := range []uint64{1, math.MaxUint64} {
		_, _, _, err := s.ChargeUsage("user", "provider", "slot", "session|part", seq,
			providerbridge.UsageMetrics{BillableCalls: 1}, "测试 <tag>")
		if err != nil {
			t.Fatal(err)
		}
		check()
	}
	reopened, err := OpenStore(path, 0)
	if err != nil {
		t.Fatal(err)
	}
	entry, user, _, err := reopened.ChargeUsage("user", "provider", "slot", "session|part", math.MaxUint64,
		providerbridge.UsageMetrics{}, "")
	if err != nil || entry.EntryID != "" || user.CreditBalance != 16 ||
		!reopened.data.BilledTurns["session|part|18446744073709551615"] {
		t.Fatalf("persisted dedup identity changed: %+v %+v %v", entry, user, err)
	}
}
