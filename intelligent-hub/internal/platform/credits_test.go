package platform

import (
	"crypto/ed25519"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"
)

func TestCreditVoucherBoundToAccountAndDurableOnce(t *testing.T) {
	path := filepath.Join(t.TempDir(), "ledger.json")
	store, err := OpenStore(path, 20)
	if err != nil {
		t.Fatal(err)
	}
	alice, token, err := store.Register("alice", "fixture-password", "Alice")
	if err != nil {
		t.Fatal(err)
	}
	bob, other, err := store.Register("bob", "fixture-password", "Bob")
	if err != nil {
		t.Fatal(err)
	}
	pub, secret, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	gw := NewGateway(nil, nil, store, "", "", "")
	handler := gw.Handler()
	post := func(auth, body string) *httptest.ResponseRecorder {
		w := httptest.NewRecorder()
		r := httptest.NewRequest(http.MethodPost, "/api/v1/billing/topup", strings.NewReader(body))
		r.Header.Set("Authorization", "Bearer "+auth)
		handler.ServeHTTP(w, r)
		return w
	}
	sign := func(uid string, amount int64, expiry int64) string {
		data := fmt.Sprintf("mot-credit-v1.%s.0123456789abcdef0123456789abcdef.%d.%d", uid, amount, expiry)
		return fmt.Sprintf(`{"voucher":"%s:%x"}`, data, ed25519.Sign(secret, []byte(data)))
	}
	expires := time.Now().Unix() + 300
	body := sign(alice.UserID, 50, expires)
	if w := post(token, body); w.Code != 503 {
		t.Fatal(w.Code)
	}
	if gw.ConfigureCreditIssuer("invalid") == nil {
		t.Fatal("accepted malformed public key")
	}
	if err := gw.ConfigureCreditIssuer(hex.EncodeToString(pub)); err != nil {
		t.Fatal(err)
	}
	for _, tc := range []struct {
		auth, data string
		status     int
	}{
		{"", body, 401}, {other, body, 403}, {token, `{"amount":50}`, 400},
		{token, strings.Replace(body, ".50.", ".80.", 1), 403},
		{token, body + "{}", 400}, {token, body + strings.Repeat(" ", 2048), 400},
		{token, sign(alice.UserID, 50, 1), 409},
		{token, sign(alice.UserID, -1, expires), 403},
		{token, sign(alice.UserID, 1000001, expires), 403},
	} {
		if w := post(tc.auth, tc.data); w.Code != tc.status {
			t.Fatalf("want HTTP %d got %d: %s", tc.status, w.Code, w.Body)
		}
	}
	store.filePath = filepath.Join(path, "invalid-child")
	if w := post(token, body); w.Code != 503 {
		t.Fatal(w.Code)
	}
	store.filePath = path
	if current, _ := store.GetUser(alice.UserID); current != alice || len(store.creditIndex) != 0 ||
		len(store.ListUserLedger(alice.UserID, 10)) != 1 {
		t.Fatal("invalid or uncommitted grant altered the ledger")
	}

	type result struct {
		Entry    BillingEntry `json:"entry"`
		Replayed bool         `json:"replayed"`
		User     PublicUser   `json:"user"`
	}
	const n = 8
	results := make([]result, n)
	var wg sync.WaitGroup
	for i := range results {
		wg.Add(1)
		go func(i int) {
			defer wg.Done()
			w := post(token, body)
			if w.Code != 200 || json.Unmarshal(w.Body.Bytes(), &results[i]) != nil {
				t.Errorf("redeem %d: HTTP %d", i, w.Code)
			}
		}(i)
	}
	wg.Wait()
	posted := 0
	for _, r := range results {
		if !r.Replayed {
			posted++
		}
		if r.Entry != results[0].Entry || r.User.CreditBalance != 70 || r.User.TotalRecharged != 70 {
			t.Fatal("inconsistent receipt or balance")
		}
	}
	if posted != 1 {
		t.Fatalf("posted %d times", posted)
	}
	for _, tc := range []struct{ auth, data string }{
		{token, sign(alice.UserID, 51, expires)}, {other, sign(bob.UserID, 50, expires)},
	} {
		if w := post(tc.auth, tc.data); w.Code != 409 {
			t.Fatalf("conflicting grant: %d", w.Code)
		}
	}
	reopened, err := OpenStore(path, 20)
	if err != nil {
		t.Fatal(err)
	}
	gw.store = reopened
	w := post(token, body)
	var receipt result
	if w.Code != 200 || json.Unmarshal(w.Body.Bytes(), &receipt) != nil || !receipt.Replayed ||
		receipt.Entry != results[0].Entry || len(reopened.ListUserLedger(alice.UserID, 10)) != 2 {
		t.Fatal("lost original receipt after restart")
	}
	if current, _ := reopened.GetUser(bob.UserID); current != bob {
		t.Fatal("second account altered")
	}
}

func TestInvalidCreditLedgerIsNeverReinitialized(t *testing.T) {
	path := filepath.Join(t.TempDir(), "platform.json")
	for _, data := range []string{"", "null", `{"ledger":[{"credit_id":"orphan","kind":"topup"}]}`} {
		if err := os.WriteFile(path, []byte(data), 0600); err != nil {
			t.Fatal(err)
		}
		if _, err := OpenStore(path, 50); err == nil {
			t.Fatal("accepted corrupt ledger")
		}
		if raw, err := os.ReadFile(path); err != nil || string(raw) != data {
			t.Fatal("ledger replaced")
		}
	}
}
