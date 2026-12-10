package platform

import (
	"context"
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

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
}

func TestVoiceProxyReusesHTTPConnection(t *testing.T) {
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
