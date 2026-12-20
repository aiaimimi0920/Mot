package platform

import (
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/providerbridge"
)

type beforeBody struct {
	io.Reader
	firstRead func()
}

func (body *beforeBody) Read(buf []byte) (int, error) {
	if body.firstRead != nil {
		body.firstRead()
		body.firstRead = nil
	}
	return body.Reader.Read(buf)
}

func TestProtectedWritesRecheckSessionAfterUpload(t *testing.T) {
	st, err := OpenStore("", 20)
	if err != nil {
		t.Fatal(err)
	}
	user, _, err := st.Register("write-owner", "test-pass-12345", "")
	if err != nil {
		t.Fatal(err)
	}
	var upstream atomic.Int32
	peer := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		upstream.Add(1)
		fmt.Fprint(w, `{"ok":true,"provider_id":"p"}`)
	}))
	defer peer.Close()
	manager := providerbridge.NewManager(nil, nil)
	defer manager.Close()
	g := NewGateway(nil, manager, st, "", "", "")
	if err := g.ConfigureOperator(user.UserID); err != nil {
		t.Fatal(err)
	}
	if err := g.ConfigureCreditIssuer(strings.Repeat("cf", 32)); err != nil {
		t.Fatal(err)
	}
	h := g.Handler()
	for _, tc := range []struct{ path, data string }{
		{"providers", fmt.Sprintf(`{"provider_id":"p","base_url":%q,"api_key":"fixture"}`, peer.URL)},
		{"providers/probe", `{"provider_id":"missing"}`},
		{"providers/config-ai", `{"provider_id":"missing","clear":true}`},
		{"games/bind", `{"slot_id":"slot","provider_id":"missing"}`},
		{"games/unbind", `{"slot_id":"slot"}`},
		{"games/invoke", `{"slot_id":"slot","provider_session_id":"sid","request_id":"0123456789abcdef0123456789abcdef","command":"向右"}`},
		{"games/decide-queue", `{"session_id":"sid","queue_id":"q","queue_digest":"digest","fingerprint":"f","approved":true}`},
		{"billing/topup", `{"voucher":"fixture"}`},
	} {
		t.Run(tc.path, func(t *testing.T) {
			_, token, err := st.Login("write-owner", "test-pass-12345")
			if err != nil {
				t.Fatal(err)
			}
			body := &beforeBody{strings.NewReader(tc.data), func() {
				if g.providerMu.TryLock() {
					g.providerMu.Unlock()
				} else {
					t.Error("slow upload held provider mutation lock")
				}
				if err := st.Logout(token); err != nil {
					t.Fatal(err)
				}
			}}
			r := httptest.NewRequest(http.MethodPost, "/api/v1/"+tc.path, body)
			r.Header.Set("Authorization", "Bearer "+token)
			w := httptest.NewRecorder()
			h.ServeHTTP(w, r)
			if body.firstRead != nil || w.Code != http.StatusUnauthorized {
				t.Fatalf("upload after logout: got %d, want 401", w.Code)
			}
		})
	}
	if upstream.Load() != 0 || len(st.ListProviders()) != 0 {
		t.Fatal("logged-out request called upstream or modified the provider directory")
	}
}
