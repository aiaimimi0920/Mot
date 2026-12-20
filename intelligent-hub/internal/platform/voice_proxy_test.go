package platform

import (
	"context"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
)

func TestVoiceWriteRechecksOperatorAfterReadingBody(t *testing.T) {
	t.Setenv("MOT_VOICE_ADMIN_TOKEN", strings.Repeat("da", 32))
	var forwarded atomic.Int32
	peer := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		forwarded.Add(1)
		fmt.Fprint(w, `{"ok":true}`)
	}))
	defer peer.Close()
	s, err := OpenStore(filepath.Join(t.TempDir(), "accounts.json"), 50)
	if err != nil {
		t.Fatal(err)
	}
	if err := s.StartDesktopSession(nil); err != nil {
		t.Fatal(err)
	}
	user, _, err := s.Register("voice-owner", "test-pass-12345", "")
	if err != nil {
		t.Fatal(err)
	}
	g := NewGateway(nil, nil, s, "", "", "")
	defer g.voiceClient.CloseIdleConnections()
	g.voiceDaemonURL = peer.URL
	if err := g.ConfigureOperator(user.UserID); err != nil {
		t.Fatal(err)
	}
	const addr = "127.0.0.1:12345"
	handler := g.DesktopHandler(addr)
	for _, path := range []string{"voice/mode", "voice/config"} {
		t.Run(path, func(t *testing.T) {
			_, token, err := s.Login("voice-owner", "test-pass-12345")
			if err != nil {
				t.Fatal(err)
			}
			post := func(route string, body io.Reader, want int) {
				t.Helper()
				r := httptest.NewRequest(http.MethodPost, "http://"+addr+"/api/v1/"+route, body)
				r.Header.Set("Authorization", "Bearer "+token)
				w := httptest.NewRecorder()
				handler.ServeHTTP(w, r)
				if w.Code != want {
					t.Errorf("%s: got HTTP %d, want %d", route, w.Code, want)
				}
			}
			payload := `{"mode":"dual","controller_epoch":7}`
			if path == "voice/config" {
				payload = `{"vad":{"voice_input_enabled":true},"controller_epoch":7}`
			}
			before := forwarded.Load()
			post(path, strings.NewReader(payload), http.StatusOK)
			// Logout completes between initial admission and arrival of the first byte.
			post(path, &beforeBody{strings.NewReader(payload), func() {
				post("auth/logout", nil, http.StatusOK)
			}}, http.StatusUnauthorized)
			post(path, strings.NewReader(payload), http.StatusUnauthorized)
			if got := forwarded.Load() - before; got != 1 {
				t.Errorf("forwarded %d writes, expected only the first", got)
			}
		})
	}
}

func TestVoiceRequestBodyRejectsTruncationAndNonObject(t *testing.T) {
	for _, tc := range []struct {
		body string
		code int
	}{
		{`{}`, http.StatusOK},
		{`[]`, http.StatusBadRequest},
		{`{}`, http.StatusRequestEntityTooLarge},
	} {
		body := tc.body
		if tc.code == http.StatusRequestEntityTooLarge {
			body += strings.Repeat(" ", 1<<20)
		}
		w := httptest.NewRecorder()
		r := httptest.NewRequest(http.MethodPost, "/api/v1/voice/mode", strings.NewReader(body))
		_, ok := readVoiceRequestBody(w, r)
		if got := w.Result().StatusCode; got != tc.code || ok != (tc.code == http.StatusOK) {
			t.Fatalf("got status=%d ok=%v, expected %d", got, ok, tc.code)
		}
	}
}

func TestVoiceProxyRejectsInvalidResponseAndOrigin(t *testing.T) {
	t.Setenv("MOT_VOICE_ADMIN_TOKEN", strings.Repeat("ab", 32))
	peer := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		fmt.Fprint(w, `{"ok":true}`)
		if r.URL.Query().Has("oversized") {
			fmt.Fprint(w, strings.Repeat(" ", 2<<20))
		}
	}))
	defer peer.Close()
	g := NewGateway(nil, nil, nil, "", "", "")
	g.voiceDaemonURL = peer.URL
	run := func(path string, want int) {
		t.Helper()
		w := httptest.NewRecorder()
		g.proxyVoiceDaemon(context.Background(), w, http.MethodGet, path, nil)
		if w.Code != want {
			t.Fatalf("status=%d, wanted %d: %s", w.Code, want, w.Body)
		}
	}
	run("/voice/v1/status", http.StatusOK)
	run("/voice/v1/status?oversized", http.StatusBadGateway)
	g.voiceDaemonURL = peer.URL + "?unexpected=1"
	run("/voice/v1/status", http.StatusBadGateway)
	g.voiceDaemonURL = "http://localhost:19450"
	run("/voice/v1/status", http.StatusBadGateway)
}

func TestVoiceProxyReusesHTTPConnection(t *testing.T) {
	t.Setenv("MOT_VOICE_ADMIN_TOKEN", strings.Repeat("ab", 32))
	remotes := make(chan string, 2)
	peer := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		remotes <- r.RemoteAddr
		fmt.Fprint(w, `{"ok":true}`)
	}))
	defer peer.Close()
	g := NewGateway(nil, nil, nil, "", "", "")
	defer g.voiceClient.CloseIdleConnections()
	g.voiceDaemonURL = peer.URL
	for i := 0; i < 2; i++ {
		w := httptest.NewRecorder()
		g.proxyVoiceDaemon(context.Background(), w, http.MethodGet, "/voice/v1/status", nil)
		if w.Code != http.StatusOK || w.Body.String() != `{"ok":true}` {
			t.Fatalf("unexpected proxy response: %d %s", w.Code, w.Body)
		}
	}
	if first, second := <-remotes, <-remotes; first != second {
		t.Fatalf("voice requests used different connections: %s vs %s", first, second)
	}
}

func TestVoiceProxyRequiresIndependentAdminCredential(t *testing.T) {
	t.Setenv("MOT_VOICE_ADMIN_TOKEN", "")
	t.Setenv("MOT_VOICE_TOKEN", strings.Repeat("ef", 32))
	peer := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "Bearer "+strings.Repeat("ac", 32) {
			t.Error("unexpected request without valid admin credential")
		}
		http.Error(w, "private upstream detail", http.StatusUnauthorized)
	}))
	defer peer.Close()
	g := NewGateway(nil, nil, nil, "", "", "")
	g.voiceDaemonURL = peer.URL
	for _, entry := range []struct {
		token  string
		status int
	}{{"", 503}, {"short", 503}, {strings.Repeat("x", 64), 503}, {strings.Repeat("ac", 32), 502}} {
		g.voiceAdminToken = entry.token
		w := httptest.NewRecorder()
		g.proxyVoiceDaemon(context.Background(), w, http.MethodGet, "/voice/v1/status", nil)
		if w.Code != entry.status || strings.Contains(w.Body.String(), "private upstream detail") {
			t.Fatalf("unexpected handling of admin authentication failure: %d", w.Code)
		}
	}
}
