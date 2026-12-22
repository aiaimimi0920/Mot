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

func TestProviderChangeSerializesProbeButNotUpload(t *testing.T) {
	st, err := OpenStore("", 20)
	if err != nil {
		t.Fatal(err)
	}
	user, token, err := st.Register("slow-owner", "test-pass-12345", "")
	if err != nil {
		t.Fatal(err)
	}
	manager := providerbridge.NewManager(nil, nil)
	defer manager.Close()
	g := NewGateway(nil, manager, st, "", "", "")
	if err := g.ConfigureOperator(user.UserID); err != nil {
		t.Fatal(err)
	}
	h := g.Handler()
	call := func(method, path string, body io.Reader) int {
		r := httptest.NewRequest(method, "/api/v1/"+path, body)
		r.Header.Set("Authorization", "Bearer "+token)
		w := httptest.NewRecorder()
		h.ServeHTTP(w, r)
		return w.Code
	}
	var upstream atomic.Int32
	peer := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		upstream.Add(1)
		if got := call(http.MethodDelete, "providers?provider_id=p", nil); got != http.StatusConflict {
			t.Errorf("delete during probe: got %d, want 409", got)
		}
		fmt.Fprint(w, `{"ok":true,"provider_id":"p"}`)
	}))
	defer peer.Close()
	data := fmt.Sprintf(`{"provider_id":"p","base_url":%q,"api_key":"fixture"}`, peer.URL)
	body := &beforeBody{strings.NewReader(data), func() {
		if got := call(http.MethodPost, "providers/probe", strings.NewReader(`{"provider_id":"missing"}`)); got != http.StatusNotFound {
			t.Fatalf("independent probe during upload: got %d, want 404", got)
		}
	}}
	if got := call(http.MethodPost, "providers", body); got != http.StatusOK || upstream.Load() != 1 {
		t.Fatalf("save: status %d, upstream calls %d", got, upstream.Load())
	}
	if got := call(http.MethodDelete, "providers?provider_id=p", nil); got != http.StatusOK {
		t.Fatalf("delete after save: got %d, want 200", got)
	}
}

func TestSlotWritesRequireOneBoundedDocument(t *testing.T) {
	st, err := OpenStore("", 20)
	if err != nil {
		t.Fatal(err)
	}
	_, token, err := st.Register("slot-owner", "test-pass-12345", "")
	if err != nil {
		t.Fatal(err)
	}
	g := NewGateway(nil, nil, st, "", "", "")
	for _, suffix := range []string{" {}", strings.Repeat(" ", 64<<10)} {
		r := httptest.NewRequest(http.MethodPost, "/api/v1/games/unbind", strings.NewReader(`{"slot_id":"slot"}`+suffix))
		r.Header.Set("Authorization", "Bearer "+token)
		w := httptest.NewRecorder()
		if _, ok := g.readSlotWrite(w, r, &struct {
			SlotID string `json:"slot_id"`
		}{}); ok || w.Code != http.StatusBadRequest {
			t.Fatalf("invalid upload: got %d, want 400", w.Code)
		}
	}
}
