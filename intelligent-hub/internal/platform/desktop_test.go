package platform

import (
	"bytes"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/providerbridge"
)

func TestDesktopSessionIsEphemeral(t *testing.T) {
	path := filepath.Join(t.TempDir(), "accounts.json")
	open := func() *Store {
		s, err := OpenStore(path, 50)
		if err != nil {
			t.Fatal(err)
		}
		return s
	}
	setup := open()
	if err := setup.StartDesktopSession(nil); err != nil {
		t.Fatal(err)
	}
	user, stale, err := setup.Register("desktop", "test-pass-12345", "")
	if err != nil {
		t.Fatal(err)
	}
	s := open()
	p := RegisteredProvider{ProviderID: "mot-local", APIKey: strings.Repeat("b", 64), BaseURL: "http://127.0.0.1:1234",
		Online: true, BaseCreditsPerCall: 9, CreditsPer1KTokens: 0}
	if err := s.StartDesktopSession(&p); err != nil {
		t.Fatal(err)
	}
	_, tok, err := s.Login("desktop", "test-pass-12345")
	if err != nil {
		t.Fatal(err)
	}
	if _, _, ok := s.DefaultActiveUserAndProvider(); ok {
		t.Fatal("auto-binding must be disabled")
	}
	p.AIConfigured = true
	if saved, err := s.UpsertProvider(p); err != nil || saved.APIKey != "" || !saved.HasAPIKey || !saved.AIConfigured {
		t.Fatal("probe did not return sanitized metadata")
	}
	if err := s.DeleteProvider(p.ProviderID); err == nil {
		t.Fatal("private provider deleted")
	}
	for _, change := range []func(*RegisteredProvider){
		func(v *RegisteredProvider) { v.APIKey = "" },
		func(v *RegisteredProvider) { v.BaseURL += "1" },
		func(v *RegisteredProvider) { v.ProviderID = "other" },
	} {
		bad := p
		change(&bad)
		if _, err := s.UpsertProvider(bad); err == nil {
			t.Fatal("private provider replaced")
		}
	}
	bound, _, err := s.CheckBalanceForProvider(user.UserID, p.ProviderID)
	if err != nil || bound.APIKey != p.APIKey {
		t.Fatal("private attach unavailable")
	}
	entry, _, _, err := s.ChargeUsage(user.UserID, p.ProviderID, "game", "turn", 1, providerbridge.UsageMetrics{}, "")
	if err != nil || entry.DeltaCredits != -9 {
		t.Fatalf("unexpected charge: %d %v", entry.DeltaCredits, err)
	}
	raw, err := os.ReadFile(path)
	if err != nil || bytes.Contains(raw, []byte(p.APIKey)) || bytes.Contains(raw, []byte(stale)) ||
		bytes.Contains(raw, []byte(tok)) || bytes.Contains(raw, []byte(p.BaseURL)) {
		t.Fatal("unexpected disk state")
	}
	reopened := open()
	account, ok := reopened.GetUser(user.UserID)
	if !ok || account.CreditBalance != 41 || len(reopened.ListProviders()) != 0 {
		t.Fatal("wrong lifetime for account or local provider")
	}
	g := NewGateway(nil, nil, s, "", "", "")
	if err := g.ConfigureOperator(user.UserID); err != nil {
		t.Fatal(err)
	}
	h := g.DesktopHandler("127.0.0.1:12345")
	for _, tc := range []struct {
		token, origin string
		status        int
	}{
		{stale, "", 401}, {"", "", 401}, {tok, "http://example.org", 403}, {tok, "", 200},
	} {
		w := httptest.NewRecorder()
		r := httptest.NewRequest(http.MethodGet, "http://127.0.0.1:12345/api/v1/providers", nil)
		r.Header.Set("Authorization", "Bearer "+tc.token)
		r.Header.Set("Origin", tc.origin)
		h.ServeHTTP(w, r)
		if w.Code != tc.status || strings.Contains(w.Body.String(), p.APIKey) {
			t.Errorf("unexpected provider response: HTTP %d, expected %d", w.Code, tc.status)
		}
	}
}
