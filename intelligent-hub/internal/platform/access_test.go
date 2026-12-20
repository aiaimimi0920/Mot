package platform

import (
	"fmt"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/providerbridge"
)

func TestManagementNeedsExplicitOperatorBeforeAnyUpstreamCall(t *testing.T) {
	t.Setenv("MOT_VOICE_ADMIN_TOKEN", strings.Repeat("cd", 32))
	st, err := OpenStore("", 20)
	if err != nil {
		t.Fatal(err)
	}
	alice, a, err := st.Register("alice", "fixture-password", "Alice")
	if err != nil {
		t.Fatal(err)
	}
	var upstream atomic.Int32
	peer := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		upstream.Add(1)
		if strings.HasPrefix(r.URL.Path, "/voice/") && r.Header.Get("Authorization") != "Bearer "+strings.Repeat("cd", 32) {
			t.Error("did not use the dedicated voice credential")
		}
		fmt.Fprint(w, `{"ok":true,"provider_id":"p","provider_name":"Fixture"}`)
	}))
	defer peer.Close()
	manager := providerbridge.NewManager(nil, nil)
	defer manager.Close()
	g := NewGateway(nil, manager, st, "", "", "")
	g.voiceDaemonURL = peer.URL
	h := g.Handler()
	call := func(token, method, path, body string, status int) string {
		t.Helper()
		w := httptest.NewRecorder()
		r := httptest.NewRequest(method, "/api/v1/"+path, strings.NewReader(body))
		r.Header.Set("Authorization", "Bearer "+token)
		h.ServeHTTP(w, r)
		if w.Code != status {
			t.Fatalf("%s %s: %d want %d: %s", method, path, w.Code, status, w.Body)
		}
		return w.Body.String()
	}
	add := fmt.Sprintf(`{"base_url":%q,"api_key":"do-not-return"}`, peer.URL)
	call(a, "POST", "providers", add, 403)
	if g.ConfigureOperator(alice.Username) == nil || g.ConfigureOperator("usr-unknown") == nil {
		t.Fatal("configured by name or unknown ID")
	}
	if err := g.ConfigureOperator(alice.UserID); err != nil {
		t.Fatal(err)
	}
	_, bob, err := st.Register("bob", "another-password", "Bob")
	if err != nil {
		t.Fatal(err)
	}
	for _, entry := range []struct{ method, path, body string }{
		{"POST", "providers", add}, {"DELETE", "providers?provider_id=p", ""},
		{"POST", "providers/probe", `{"provider_id":"p"}`},
		{"POST", "providers/config-ai", `{"provider_id":"p","clear":true}`},
		{"GET", "voice/status", ""}, {"GET", "voice/config", ""},
		{"POST", "voice/config", "{}"}, {"POST", "voice/mode", "{}"},
	} {
		call("", entry.method, entry.path, entry.body, 401)
		call(bob, entry.method, entry.path, entry.body, 403)
	}
	if upstream.Load() != 0 {
		t.Fatal("upstream called without permission")
	}
	call(a, "POST", "providers", add, 200)
	if strings.Contains(call(bob, "GET", "providers", "", 200), "do-not-return") {
		t.Fatal("secret in public listing")
	}
	call(a, "POST", "providers/config-ai", `{"provider_id":"typo","clear":true}`, 404)
	call(a, "POST", "providers/config-ai", `{"provider_id":"p"}`, 400)
	call(a, "GET", "voice/status", "", 200)
	if upstream.Load() != 2 {
		t.Fatalf("unintended global configuration calls: %d", upstream.Load())
	}
	if _, _, ok := st.DefaultActiveUserAndProvider(); ok {
		t.Fatal("auto-selected payer on a shared device")
	}
	if err := g.ConfigureOperator(""); err != nil {
		t.Fatal(err)
	}
	call(a, "GET", "voice/status", "", 403)
}

func TestAccountAndDirectoryWriteFailureDoNotIssueRightsOrLoseProvider(t *testing.T) {
	path := filepath.Join(t.TempDir(), "platform.json")
	st, err := OpenStore(path, 13)
	if err != nil {
		t.Fatal(err)
	}
	broken := filepath.Join(path, "under-file")
	st.filePath = broken
	if _, tok, err := st.Register("alice", "fixture-password", ""); err != errAuthSave || tok != "" ||
		len(st.data.Users)+len(st.data.Sessions)+len(st.data.UserByName)+len(st.data.Ledger) != 0 {
		t.Fatal("failed registration left account, session or trial credits")
	}
	st.filePath = path
	user, tok, err := st.Register("alice", "fixture-password", "")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := st.UpsertProvider(RegisteredProvider{ProviderID: "p"}); err != nil {
		t.Fatal(err)
	}
	st.filePath = broken
	if _, other, err := st.Login("alice", "fixture-password"); err != errAuthSave || other != "" || len(st.data.Sessions) != 1 {
		t.Fatal("failed login left another session")
	}
	if err := st.DeleteProvider("p"); err == nil {
		t.Fatal("silently deleted provider")
	}
	if _, ok := st.GetProvider("p"); !ok {
		t.Fatal("lost provider in memory")
	}
	if err := st.Logout(tok); err != errAuthSave {
		t.Fatal("unconfirmed logout reported success")
	}
	if _, ok := st.Authenticate(tok); ok {
		t.Fatal("logout failure left usable credentials")
	}
	if err := st.Logout(tok); err != errAuthSave {
		t.Fatal("logout retry incorrectly succeeded")
	}
	st.filePath = path
	if err := st.Logout(tok); err != nil {
		t.Fatal(err)
	}
	reopened, err := OpenStore(path, 13)
	if err != nil {
		t.Fatal(err)
	}
	if _, ok := reopened.Authenticate(tok); ok || len(reopened.ListUserLedger(user.UserID, 10)) != 1 {
		t.Fatal("revocation or signup grant wrong after reopen")
	}
}
