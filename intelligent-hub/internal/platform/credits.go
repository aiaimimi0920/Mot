package platform

import (
	"crypto/ed25519"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math"
	"net/http"
	"strconv"
	"strings"
	"time"
)

type creditIssuer ed25519.PublicKey

// ConfigureCreditIssuer is startup-only. The signing key never belongs on this host.
func (g *Gateway) ConfigureCreditIssuer(encoded string) error {
	g.creditIssuer = nil
	if encoded == "" {
		return nil
	}
	key, err := hex.DecodeString(encoded)
	if err != nil || len(key) != ed25519.PublicKeySize {
		return fmt.Errorf("MOT_CREDIT_ISSUER_PUBLIC_KEY must be a hex Ed25519 public key")
	}
	g.creditIssuer = key
	return nil
}

type creditGrant struct {
	userID, id      string
	amount, expires int64
}

// Versioned ASCII fields avoid depending on a particular JSON serializer.
func (key creditIssuer) verify(voucher, userID string) (creditGrant, bool) {
	payload, signature, ok := strings.Cut(voucher, ":")
	sig, err := hex.DecodeString(signature)
	if !ok || err != nil || len(key) != ed25519.PublicKeySize ||
		!ed25519.Verify(ed25519.PublicKey(key), []byte(payload), sig) {
		return creditGrant{}, false
	}
	p := strings.Split(payload, ".")
	if len(p) != 5 || p[0] != "mot-credit-v1" || p[1] != userID || len(p[2]) != 32 {
		return creditGrant{}, false
	}
	if _, err := hex.DecodeString(p[2]); err != nil || strings.ToLower(p[2]) != p[2] {
		return creditGrant{}, false
	}
	amount, errAmount := strconv.ParseInt(p[3], 10, 64)
	expires, errExpiry := strconv.ParseInt(p[4], 10, 64)
	if errAmount != nil || errExpiry != nil || amount <= 0 || amount > 1_000_000 ||
		strconv.FormatInt(amount, 10) != p[3] || expires <= 0 || strconv.FormatInt(expires, 10) != p[4] {
		return creditGrant{}, false
	}
	return creditGrant{userID, p[2], amount, expires}, true
}

var errCreditRejected = errors.New("充值凭证已过期或与既有交易冲突")

func (s *Store) redeem(grant creditGrant) (PublicUser, BillingEntry, bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	acct := s.data.Users[grant.userID]
	if acct == nil {
		return PublicUser{}, BillingEntry{}, false, errCreditRejected
	}
	if i, ok := s.creditIndex[grant.id]; ok {
		entry := s.data.Ledger[i]
		if entry.UserID != grant.userID || entry.DeltaCredits != grant.amount {
			return PublicUser{}, BillingEntry{}, false, errCreditRejected
		}
		// A lost receipt remains retrievable even if the original grant expired.
		return acct.Public(), entry, true, nil
	}
	now := time.Now()
	if now.Unix() >= grant.expires || acct.CreditBalance > math.MaxInt64-grant.amount ||
		acct.TotalRecharged > math.MaxInt64-grant.amount {
		return PublicUser{}, BillingEntry{}, false, errCreditRejected
	}
	before := *acct
	acct.CreditBalance += grant.amount
	acct.TotalRecharged += grant.amount
	entry := BillingEntry{
		EntryID: billingEntryID(), TimestampMs: now.UnixMilli(), UserID: grant.userID,
		Kind: "topup", CreditID: grant.id, DeltaCredits: grant.amount,
		BalanceAfter: acct.CreditBalance, Note: fmt.Sprintf("凭证充值 +%d 点", grant.amount),
	}
	index := len(s.data.Ledger)
	s.data.Ledger = append(s.data.Ledger, entry)
	if err := s.saveLocked(); err != nil {
		*acct = before
		s.data.Ledger = s.data.Ledger[:index]
		return PublicUser{}, BillingEntry{}, false, fmt.Errorf("persist credit: %w", err)
	}
	s.creditIndex[grant.id] = index
	return acct.Public(), entry, false, nil
}

func (g *Gateway) redeemCredit(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		writeErr(w, http.StatusMethodNotAllowed, "POST required")
		return
	}
	if _, ok := g.requireUser(w, r); !ok {
		return
	}
	if len(g.creditIssuer) == 0 {
		writeErr(w, http.StatusServiceUnavailable, "未配置充值凭证签发方，无法充值")
		return
	}
	var req struct {
		Voucher string `json:"voucher"`
	}
	d := json.NewDecoder(http.MaxBytesReader(w, r.Body, 2048))
	d.DisallowUnknownFields()
	if d.Decode(&req) != nil || d.Decode(new(any)) != io.EOF {
		writeErr(w, http.StatusBadRequest, "请仅提交充值凭证")
		return
	}
	user, ok := g.requireUser(w, r)
	if !ok {
		return
	}
	grant, ok := g.creditIssuer.verify(req.Voucher, user.UserID)
	if !ok {
		writeErr(w, http.StatusForbidden, "充值凭证无效或不属于当前账户")
		return
	}
	updated, entry, replayed, err := g.store.redeem(grant)
	if errors.Is(err, errCreditRejected) {
		writeErr(w, http.StatusConflict, err.Error())
		return
	}
	if err != nil {
		writeErr(w, http.StatusServiceUnavailable, "充值未能保存，请用同一凭证重试")
		return
	}
	// Crediting the account does not authorize resuming a suspended game.
	writeJSON(w, http.StatusOK, map[string]any{
		"ok": true, "user": updated, "entry": entry, "replayed": replayed,
	})
}
