package server_test

import (
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/server"
)

func TestTrustedMutationsRequireCSRFAndPostJSON(t *testing.T) {
	h := server.NewTrustedConsentHandler(newTestHubEngine(t), server.AuthRegistry{})
	for _, tc := range []struct {
		method, contentType, origin string
		want                        int
	}{
		{"GET", "", "", http.StatusMethodNotAllowed},
		{"POST", "text/plain", "", http.StatusUnsupportedMediaType},
		{"POST", "application/json", "", http.StatusUnauthorized},
		{"POST", "application/json", "https://evil.example", http.StatusForbidden},
	} {
		req := httptest.NewRequest(tc.method, "http://127.0.0.1/trusted/decide-resume", strings.NewReader(`{}`))
		req.Header.Set("Content-Type", tc.contentType)
		req.Header.Set("Origin", tc.origin)
		rec := httptest.NewRecorder()
		h.ServeHTTP(rec, req)
		if rec.Code != tc.want {
			t.Fatalf("%+v: got HTTP %d", tc, rec.Code)
		}
	}
}
