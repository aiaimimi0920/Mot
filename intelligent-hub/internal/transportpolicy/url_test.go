package transportpolicy

import "testing"

func TestEndpointTransportAuthenticationBoundary(t *testing.T) {
	for _, tc := range []struct {
		url, token string
		ok         bool
	}{
		{"http://127.0.0.1:8000/execute", "", true},
		{"http://[::1]:8000/execute", "", true},
		{"http://192.0.2.1/execute", "secret", false},
		{"https://remote.example/execute", "", false},
		{"https://remote.example/execute", "secret", true},
		{"https://user:pass@remote.example/execute", "secret", false},
		{"ftp://127.0.0.1/execute", "", false},
	} {
		if err := ValidateEndpoint(tc.url, tc.token); (err == nil) != tc.ok {
			t.Fatalf("%s: err=%v want allowed=%v", tc.url, err, tc.ok)
		}
	}
}
