package providerbridge

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

func TestPendingChargesRejectsUntrustedPages(t *testing.T) {
	valid := DesktopCharge{UserID: "user", ProviderID: "mot-local", SlotID: "slot", SessionID: "psess-a", Seq: 1,
		Prompt: 1, Completion: 1, Total: 2, Calls: 1, Base: 2, PerThousand: 5}
	bad := valid
	bad.UserID = "other"
	missing := map[string]any{}
	raw, _ := json.Marshal(valid)
	if err := json.Unmarshal(raw, &missing); err != nil {
		t.Fatal(err)
	}
	delete(missing, "billable_calls")
	for name, items := range map[string]any{"wrong-owner": []DesktopCharge{valid, bad},
		"duplicate": []DesktopCharge{valid, valid}, "missing-counter": []any{valid, missing}, "null": nil} {
		t.Run(name, func(t *testing.T) {
			s := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				json.NewEncoder(w).Encode(map[string]any{"ok": true, "owner": "user", "charges": items})
			}))
			defer s.Close()
			m := NewManager(nil, nil)
			defer m.Close()
			if page, err := m.PendingCharges(s.URL, strings.Repeat("f", 64), "user", "mot-local"); err == nil || len(page) > 0 {
				t.Fatal("bad page exposed a debit")
			}
		})
	}
}
