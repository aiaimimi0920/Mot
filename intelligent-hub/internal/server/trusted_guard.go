package server

import (
	"mime"
	"net/http"
	"net/url"
	"strings"
)

func withTrustedRequestGuard(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		readOnly := r.URL.Path == "/" || r.URL.Path == "/trusted/status" ||
			r.URL.Path == "/trusted/pending" || r.URL.Path == "/trusted/events"
		if readOnly {
			if r.Method != http.MethodGet && r.Method != http.MethodHead {
				http.Error(w, "GET required", http.StatusMethodNotAllowed)
				return
			}
		} else if strings.HasPrefix(r.URL.Path, "/trusted/") {
			if r.Method != http.MethodPost {
				http.Error(w, "POST required", http.StatusMethodNotAllowed)
				return
			}
			mediaType, _, err := mime.ParseMediaType(r.Header.Get("Content-Type"))
			if err != nil || mediaType != "application/json" {
				http.Error(w, "application/json required", http.StatusUnsupportedMediaType)
				return
			}
		}
		if origin := r.Header.Get("Origin"); origin != "" {
			u, err := url.Parse(origin)
			scheme := "http"
			if r.TLS != nil {
				scheme = "https"
			}
			if err != nil || u.Scheme != scheme || !strings.EqualFold(u.Host, r.Host) ||
				u.User != nil || u.RawQuery != "" || u.Fragment != "" || u.Path != "" {
				http.Error(w, "Cross-origin trusted request rejected", http.StatusForbidden)
				return
			}
		}
		if r.Header.Get("Sec-Fetch-Site") == "cross-site" {
			http.Error(w, "Cross-site trusted request rejected", http.StatusForbidden)
			return
		}
		next.ServeHTTP(w, r)
	})
}
