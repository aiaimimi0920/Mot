package transportpolicy

import (
	"fmt"
	"net"
	"net/http"
	"net/url"
	"strings"
)

func IsLoopbackHost(host string) bool {
	if strings.EqualFold(host, "localhost") {
		return true
	}
	ip := net.ParseIP(host)
	return ip != nil && ip.IsLoopback()
}

// Credentials never travel over non-loopback HTTP or through URL userinfo.
func ValidateEndpoint(raw, token string) error {
	u, err := url.Parse(raw)
	if err != nil || u.Hostname() == "" || u.User != nil || u.Fragment != "" ||
		(u.Scheme != "http" && u.Scheme != "https") {
		return fmt.Errorf("endpoint must be an absolute HTTP(S) URL without userinfo or fragment")
	}
	if !IsLoopbackHost(u.Hostname()) && (u.Scheme != "https" || strings.TrimSpace(token) == "") {
		return fmt.Errorf("non-loopback endpoint requires HTTPS and explicit authentication")
	}
	return nil
}

func RejectRedirect(_ *http.Request, _ []*http.Request) error {
	return fmt.Errorf("authenticated protocol redirects are forbidden")
}
