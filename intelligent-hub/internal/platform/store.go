package platform

import (
	"bytes"
	"crypto/rand"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"math"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/providerbridge"
)

type UserAccount struct {
	UserID         string `json:"user_id"`
	Username       string `json:"username"`
	DisplayName    string `json:"display_name"`
	PasswordSalt   string `json:"password_salt"`
	PasswordHash   string `json:"password_hash"`
	CreditBalance  int64  `json:"credit_balance"`
	TotalRecharged int64  `json:"total_recharged"`
	TotalConsumed  int64  `json:"total_consumed"`
	CreatedMs      int64  `json:"created_ms"`
}

type PublicUser struct {
	UserID         string `json:"user_id"`
	Username       string `json:"username"`
	DisplayName    string `json:"display_name"`
	CreditBalance  int64  `json:"credit_balance"`
	TotalRecharged int64  `json:"total_recharged"`
	TotalConsumed  int64  `json:"total_consumed"`
	CreatedMs      int64  `json:"created_ms"`
}

func (u *UserAccount) Public() PublicUser {
	return PublicUser{
		UserID:         u.UserID,
		Username:       u.Username,
		DisplayName:    u.DisplayName,
		CreditBalance:  u.CreditBalance,
		TotalRecharged: u.TotalRecharged,
		TotalConsumed:  u.TotalConsumed,
		CreatedMs:      u.CreatedMs,
	}
}

type AuthSession struct {
	// Management rights never survive a process restart or come from JSON.
	localLogin bool
	Token      string `json:"token"`
	UserID     string `json:"user_id"`
	CreatedMs  int64  `json:"created_ms"`
	ExpiresMs  int64  `json:"expires_ms"`
}

type RegisteredProvider struct {
	ProviderID         string  `json:"provider_id"`
	Name               string  `json:"name"`
	BaseURL            string  `json:"base_url"`
	APIKey             string  `json:"api_key,omitempty"`
	HasAPIKey          bool    `json:"has_api_key"`
	AllowInsecureHTTP  bool    `json:"allow_insecure_http"`
	PlannerMode        string  `json:"planner_mode"`
	BaseCreditsPerCall int64   `json:"base_credits_per_call"`
	CreditsPer1KTokens int64   `json:"credits_per_1k_tokens"`
	AIConfigured       bool    `json:"ai_configured"`
	AIModel            *string `json:"ai_model,omitempty"`
	Online             bool    `json:"online"`
	CreatedMs          int64   `json:"created_ms"`
}

func (p RegisteredProvider) Sanitized() RegisteredProvider {
	cp := p
	cp.HasAPIKey = strings.TrimSpace(cp.APIKey) != ""
	cp.APIKey = ""
	return cp
}

type BillingEntry struct {
	EntryID          string `json:"entry_id"`
	TimestampMs      int64  `json:"timestamp_ms"`
	UserID           string `json:"user_id"`
	Kind             string `json:"kind"` // "signup_grant" | "topup" | "companion_usage"
	ProviderID       string `json:"provider_id,omitempty"`
	SlotID           string `json:"slot_id,omitempty"`
	SessionID        string `json:"session_id,omitempty"`
	ActivitySeq      uint64 `json:"activity_seq,omitempty"`
	CreditID         string `json:"credit_id,omitempty"`
	PromptTokens     int64  `json:"prompt_tokens,omitempty"`
	CompletionTokens int64  `json:"completion_tokens,omitempty"`
	TotalTokens      int64  `json:"total_tokens,omitempty"`
	BillableCalls    int64  `json:"billable_calls,omitempty"`
	BaseRate         int64  `json:"base_rate,omitempty"`
	TokenRate        int64  `json:"token_rate,omitempty"`
	DeltaCredits     int64  `json:"delta_credits"`
	BalanceAfter     int64  `json:"balance_after"`
	Note             string `json:"note"`
}

type persistedData struct {
	Users       map[string]*UserAccount        `json:"users"`        // user_id -> account
	UserByName  map[string]string              `json:"user_by_name"` // lower(username) -> user_id
	Sessions    map[string]*AuthSession        `json:"sessions"`     // token -> session
	Providers   map[string]*RegisteredProvider `json:"providers"`    // provider_id -> provider
	Ledger      []BillingEntry                 `json:"ledger"`       // append-only billing log
	BilledTurns map[string]bool                `json:"billed_turns"` // provider_session_id|seq -> true
}

type Store struct {
	mu                sync.Mutex
	desktop           bool
	localProvider     *RegisteredProvider
	revocationPending bool
	filePath          string
	initialCredits    int64
	data              persistedData
	creditIndex       map[string]int // rebuilt from the authoritative ledger on open
	encodeBuf         bytes.Buffer
	encoder           *json.Encoder // both encoder and buffer are protected by mu
}

func OpenStore(filePath string, initialCredits int64) (*Store, error) {
	if initialCredits < 0 {
		return nil, fmt.Errorf("initial credits must be non-negative")
	}
	s := &Store{
		filePath:       filePath,
		initialCredits: initialCredits,
		creditIndex:    make(map[string]int),
		data: persistedData{
			Users:       make(map[string]*UserAccount),
			UserByName:  make(map[string]string),
			Sessions:    make(map[string]*AuthSession),
			Providers:   make(map[string]*RegisteredProvider),
			Ledger:      make([]BillingEntry, 0),
			BilledTurns: make(map[string]bool),
		},
	}
	if filePath != "" {
		raw, err := os.ReadFile(filePath)
		switch {
		case os.IsNotExist(err):
			if err := s.saveLocked(); err != nil {
				return nil, err
			}
		case err != nil:
			return nil, fmt.Errorf("read platform store: %w", err)
		default:
			if !bytes.HasPrefix(bytes.TrimSpace(raw), []byte("{")) {
				return nil, fmt.Errorf("corrupt platform store: expected object")
			}
			if err := json.Unmarshal(raw, &s.data); err != nil {
				return nil, fmt.Errorf("corrupt platform store: %w", err)
			}
			for i, entry := range s.data.Ledger {
				if entry.CreditID == "" {
					continue // Legacy credits did not have issuer IDs.
				}
				if _, exists := s.creditIndex[entry.CreditID]; exists || entry.Kind != "topup" ||
					entry.DeltaCredits <= 0 || s.data.Users[entry.UserID] == nil {
					return nil, fmt.Errorf("corrupt platform store: invalid credit at ledger index %d", i)
				}
				s.creditIndex[entry.CreditID] = i
			}
			if s.data.Users == nil {
				s.data.Users = make(map[string]*UserAccount)
			}
			if s.data.UserByName == nil {
				s.data.UserByName = make(map[string]string)
			}
			if s.data.Sessions == nil {
				s.data.Sessions = make(map[string]*AuthSession)
			}
			if s.data.Providers == nil {
				s.data.Providers = make(map[string]*RegisteredProvider)
			}
			if s.data.BilledTurns == nil {
				s.data.BilledTurns = make(map[string]bool)
			}
		}
	}
	return s, nil
}

func (s *Store) saveLocked() error {
	if s.filePath == "" {
		return nil
	}
	if err := os.MkdirAll(filepath.Dir(s.filePath), 0o700); err != nil {
		return err
	}
	if s.encoder == nil {
		s.encoder = json.NewEncoder(&s.encodeBuf)
		s.encoder.SetIndent("", "  ")
	}
	s.encodeBuf.Reset()
	defer func() {
		if s.encodeBuf.Cap() > 256<<10 {
			s.encodeBuf = bytes.Buffer{}
			s.encoder = nil
		}
	}()
	snapshot := s.data
	if s.desktop {
		snapshot.Sessions = nil
	}
	if err := s.encoder.Encode(&snapshot); err != nil {
		s.encoder = nil
		return err
	}
	tmp := s.filePath + ".tmp"
	raw := s.encodeBuf.Bytes()
	if err := os.WriteFile(tmp, raw[:len(raw)-1], 0o600); err != nil {
		return err
	}
	for i := 0; i < 4; i++ {
		if err := os.Rename(tmp, s.filePath); err == nil {
			return nil
		}
		time.Sleep(2 * time.Millisecond)
	}
	return os.Rename(tmp, s.filePath)
}

func randomHex(nBytes int) string {
	buf := make([]byte, nBytes)
	_, _ = rand.Read(buf)
	return hex.EncodeToString(buf)
}

func billingEntryID() string {
	const prefix = "bill-"
	var entropy [8]byte
	_, _ = rand.Read(entropy[:])
	var id [len(prefix) + 2*len(entropy)]byte
	copy(id[:], prefix)
	hex.Encode(id[len(prefix):], entropy[:])
	return string(id[:])
}

func hashPassword(password, salt string) string {
	acc := []byte(salt + ":" + password)
	for i := 0; i < 4096; i++ {
		sum := sha256.Sum256(acc)
		acc = append(sum[:], []byte(salt)...)
	}
	final := sha256.Sum256(acc)
	return hex.EncodeToString(final[:])
}

func (s *Store) Register(username, password, displayName string) (PublicUser, string, error) {
	var zero PublicUser
	uname := strings.ToLower(strings.TrimSpace(username))
	if len(uname) < 2 || len(uname) > 48 {
		return zero, "", fmt.Errorf("用户名长度须在 2～48 个字符之间")
	}
	if len(password) < 6 {
		return zero, "", fmt.Errorf("密码长度至少为 6 位")
	}
	disp := strings.TrimSpace(displayName)
	if disp == "" {
		disp = strings.TrimSpace(username)
	}

	s.mu.Lock()
	defer s.mu.Unlock()
	if _, exists := s.data.UserByName[uname]; exists {
		return zero, "", fmt.Errorf("用户名 %q 已被注册", uname)
	}

	now := time.Now().UnixMilli()
	uid := "usr-" + randomHex(8)
	salt := randomHex(16)
	acct := &UserAccount{
		UserID:         uid,
		Username:       uname,
		DisplayName:    disp,
		PasswordSalt:   salt,
		PasswordHash:   hashPassword(password, salt),
		CreditBalance:  s.initialCredits,
		TotalRecharged: s.initialCredits,
		TotalConsumed:  0,
		CreatedMs:      now,
	}
	s.data.Users[uid] = acct
	s.data.UserByName[uname] = uid

	previousLedger := len(s.data.Ledger)
	if s.initialCredits > 0 {
		s.data.Ledger = append(s.data.Ledger, BillingEntry{
			EntryID:      "bill-" + randomHex(8),
			TimestampMs:  now,
			UserID:       uid,
			Kind:         "signup_grant",
			DeltaCredits: s.initialCredits,
			BalanceAfter: s.initialCredits,
			Note:         "新账户注册初始体验额度",
		})
	}

	tok := randomHex(32)
	s.data.Sessions[tok] = &AuthSession{
		localLogin: true,
		Token:      tok,
		UserID:     uid,
		CreatedMs:  now,
		ExpiresMs:  now + 7*24*3600*1000,
	}
	if err := s.saveLocked(); err != nil {
		delete(s.data.Sessions, tok)
		delete(s.data.Users, uid)
		delete(s.data.UserByName, uname)
		s.data.Ledger = s.data.Ledger[:previousLedger]
		return zero, "", errAuthSave
	}
	return acct.Public(), tok, nil
}

func (s *Store) Login(username, password string) (PublicUser, string, error) {
	var zero PublicUser
	uname := strings.ToLower(strings.TrimSpace(username))
	s.mu.Lock()
	defer s.mu.Unlock()
	uid, ok := s.data.UserByName[uname]
	if !ok {
		return zero, "", fmt.Errorf("账号或密码错误")
	}
	acct := s.data.Users[uid]
	if acct == nil {
		return zero, "", fmt.Errorf("账号不存在")
	}
	computed := hashPassword(password, acct.PasswordSalt)
	if subtle.ConstantTimeCompare([]byte(computed), []byte(acct.PasswordHash)) != 1 {
		return zero, "", fmt.Errorf("账号或密码错误")
	}
	now := time.Now().UnixMilli()
	tok := randomHex(32)
	s.data.Sessions[tok] = &AuthSession{
		localLogin: true,
		Token:      tok,
		UserID:     uid,
		CreatedMs:  now,
		ExpiresMs:  now + 7*24*3600*1000,
	}
	if err := s.saveLocked(); err != nil {
		delete(s.data.Sessions, tok)
		return zero, "", errAuthSave
	}
	return acct.Public(), tok, nil
}

func (s *Store) Logout(token string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if _, exists := s.data.Sessions[token]; !exists && !s.revocationPending {
		return nil
	}
	// Fail closed in this process. Retry must still persist the cancellation
	// even though Authenticate already rejects this token.
	delete(s.data.Sessions, token)
	if err := s.saveLocked(); err != nil {
		s.revocationPending = true
		return errAuthSave
	}
	s.revocationPending = false
	return nil
}

func (s *Store) Authenticate(token string) (PublicUser, bool) {
	user, _, ok := s.authenticateSession(token)
	return user, ok
}

func (s *Store) authenticateSession(token string) (PublicUser, bool, bool) {
	var zero PublicUser
	token = strings.TrimSpace(token)
	if token == "" {
		return zero, false, false
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	sess, ok := s.data.Sessions[token]
	if !ok || time.Now().UnixMilli() >= sess.ExpiresMs {
		if ok {
			delete(s.data.Sessions, token)
		}
		return zero, false, false
	}
	acct := s.data.Users[sess.UserID]
	if acct == nil {
		return zero, false, false
	}
	return acct.Public(), sess.localLogin, true
}

func (s *Store) GetUser(userID string) (PublicUser, bool) {
	var zero PublicUser
	s.mu.Lock()
	defer s.mu.Unlock()
	acct := s.data.Users[userID]
	if acct == nil {
		return zero, false
	}
	return acct.Public(), true
}

func (s *Store) CheckBalanceForProvider(userID, providerID string) (RegisteredProvider, PublicUser, error) {
	var zeroP RegisteredProvider
	var zeroU PublicUser
	s.mu.Lock()
	defer s.mu.Unlock()
	acct := s.data.Users[userID]
	if acct == nil {
		return zeroP, zeroU, fmt.Errorf("账户未登录或不存在")
	}
	prov := s.providerLocked(providerID)
	if prov == nil {
		return zeroP, acct.Public(), fmt.Errorf("未找到伴玩服务商 %q", providerID)
	}
	minRequired := prov.BaseCreditsPerCall
	if minRequired < 1 {
		minRequired = 1
	}
	if acct.CreditBalance < minRequired {
		return *prov, acct.Public(), fmt.Errorf("insufficient_credits: 当前余额 %d 点，低于服务商单次最低额度 %d 点，请先充值", acct.CreditBalance, minRequired)
	}
	return *prov, acct.Public(), nil
}

func (s *Store) ChargeUsage(
	userID, providerID, slotID, providerSessionID string,
	seq uint64,
	usage providerbridge.UsageMetrics,
	intentSummary string,
) (BillingEntry, PublicUser, bool, error) {
	return s.charge(userID, providerID, slotID, providerSessionID, seq, usage, intentSummary, false)
}

func (s *Store) charge(
	userID, providerID, slotID, providerSessionID string,
	seq uint64,
	usage providerbridge.UsageMetrics,
	intentSummary string,
	returnOriginal bool,
) (BillingEntry, PublicUser, bool, error) {
	return s.chargeAt(userID, providerID, slotID, providerSessionID, seq, usage, intentSummary, returnOriginal, nil)
}

func (s *Store) chargeAt(userID, providerID, slotID, providerSessionID string, seq uint64,
	usage providerbridge.UsageMetrics, intentSummary string, returnOriginal bool,
	recovery *providerbridge.DesktopCharge) (BillingEntry, PublicUser, bool, error) {
	var zeroE BillingEntry
	var zeroU PublicUser
	if seq == 0 || providerSessionID == "" {
		return zeroE, zeroU, false, fmt.Errorf("usage has no stable activity identity")
	}
	var seqBuf [20]byte
	dedupKey := providerSessionID + "|" + string(strconv.AppendUint(seqBuf[:0], seq, 10))

	s.mu.Lock()
	defer s.mu.Unlock()
	acct := s.data.Users[userID]
	if acct == nil {
		return zeroE, zeroU, false, fmt.Errorf("user not found")
	}
	if s.data.BilledTurns[dedupKey] {
		// A lifecycle wake may have won the race. The persisted dedup key is
		// legacy session|seq: never acknowledge a collision with another owner.
		if e, found := s.usageEntryLocked(userID, providerID, slotID, providerSessionID, seq); found {
			if s.desktop && !e.matchesUsage(usage, recovery) {
				return zeroE, acct.Public(), false, fmt.Errorf("desktop usage receipt conflict")
			}
			if !returnOriginal {
				e = zeroE
			}
			return e, acct.Public(), acct.CreditBalance <= 0, nil
		}
		return zeroE, acct.Public(), false, fmt.Errorf("usage receipt not found for account and slot")
	}
	var baseRate, tokenRate int64 = 2, 5
	if recovery != nil {
		baseRate, tokenRate = recovery.Base, recovery.PerThousand
	} else if prov := s.providerLocked(providerID); prov != nil {
		baseRate = prov.BaseCreditsPerCall
		tokenRate = prov.CreditsPer1KTokens
	}
	cost, err := CalculateTurnCost(baseRate, tokenRate, usage)
	if err != nil {
		return zeroE, acct.Public(), false, err
	}
	charged := cost
	if charged > acct.CreditBalance {
		charged = acct.CreditBalance
	}
	if charged < 0 || acct.TotalConsumed > math.MaxInt64-charged {
		return zeroE, acct.Public(), false, fmt.Errorf("invalid account totals")
	}
	previous := *acct
	acct.CreditBalance -= charged
	acct.TotalConsumed += charged
	s.data.BilledTurns[dedupKey] = true
	note := strings.TrimSpace(intentSummary)
	if note == "" {
		note = "伴玩推理与动作协同服务"
	}
	entry := BillingEntry{
		EntryID:          billingEntryID(),
		TimestampMs:      time.Now().UnixMilli(),
		UserID:           userID,
		Kind:             "companion_usage",
		ProviderID:       providerID,
		SlotID:           slotID,
		SessionID:        providerSessionID,
		ActivitySeq:      seq,
		PromptTokens:     usage.PromptTokens,
		CompletionTokens: usage.CompletionTokens,
		TotalTokens:      usage.TotalTokens,
		BillableCalls:    usage.BillableCalls,
		BaseRate:         baseRate,
		TokenRate:        tokenRate,
		DeltaCredits:     -charged,
		BalanceAfter:     acct.CreditBalance,
		Note:             note,
	}
	s.data.Ledger = append(s.data.Ledger, entry)
	if err := s.saveLocked(); err != nil {
		*acct = previous
		delete(s.data.BilledTurns, dedupKey)
		s.data.Ledger = s.data.Ledger[:len(s.data.Ledger)-1]
		return zeroE, acct.Public(), false, fmt.Errorf("persist usage charge: %w", err)
	}
	return entry, acct.Public(), acct.CreditBalance <= 0, nil
}

func (s *Store) lookupUsage(b providerbridge.SlotBinding, seq uint64) (PublicUser, BillingEntry, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	entry, found := s.usageEntryLocked(b.UserID, b.ProviderID, b.SlotID, b.ProviderSessionID, seq)
	return s.data.Users[b.UserID].Public(), entry, found
}

func (s *Store) usageEntryLocked(userID, providerID, slotID, sessionID string, seq uint64) (BillingEntry, bool) {
	for i := len(s.data.Ledger) - 1; i >= 0; i-- {
		e := s.data.Ledger[i]
		if e.Kind != "companion_usage" || e.SessionID != sessionID || e.ActivitySeq != seq {
			continue
		}
		if e.UserID != userID || e.ProviderID != providerID || e.SlotID != slotID {
			break
		}
		return e, true
	}
	return BillingEntry{}, false
}

func (s *Store) ListUserLedger(userID string, limit int) []BillingEntry {
	if limit <= 0 {
		limit = 50
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	var out []BillingEntry
	for i := len(s.data.Ledger) - 1; i >= 0 && len(out) < limit; i-- {
		if s.data.Ledger[i].UserID == userID {
			if out == nil {
				// Bound the initial allocation for callers requesting a huge,
				// sparsely populated page.
				out = make([]BillingEntry, 0, min(limit, i+1, 128))
			}
			out = append(out, s.data.Ledger[i])
		}
	}
	if out == nil {
		return []BillingEntry{}
	}
	return out
}

func (s *Store) UpsertProvider(p RegisteredProvider) (RegisteredProvider, error) {
	if p.BaseCreditsPerCall < 0 || p.CreditsPer1KTokens < 0 {
		return p, fmt.Errorf("服务商费率不能为负数")
	}
	if strings.TrimSpace(p.ProviderID) == "" {
		return p, fmt.Errorf("provider_id 不能为空")
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.desktop {
		return s.refreshLocalProviderLocked(p)
	}
	existing, ok := s.data.Providers[p.ProviderID]
	if ok && strings.TrimSpace(p.APIKey) == "" && existing.BaseURL == p.BaseURL {
		p.APIKey = existing.APIKey
	}
	if p.CreatedMs == 0 {
		p.CreatedMs = time.Now().UnixMilli()
	}
	cp := p
	s.data.Providers[p.ProviderID] = &cp
	if err := s.saveLocked(); err != nil {
		if ok {
			s.data.Providers[p.ProviderID] = existing
		} else {
			delete(s.data.Providers, p.ProviderID)
		}
		return RegisteredProvider{}, fmt.Errorf("服务商配置未能保存")
	}
	return cp.Sanitized(), nil
}

func (s *Store) ListProviders() []RegisteredProvider {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.localProvider != nil {
		return []RegisteredProvider{s.localProvider.Sanitized()}
	}
	keys := make([]string, 0, len(s.data.Providers))
	for k := range s.data.Providers {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	out := make([]RegisteredProvider, 0, len(keys))
	for _, k := range keys {
		out = append(out, s.data.Providers[k].Sanitized())
	}
	return out
}

func (s *Store) GetProvider(providerID string) (RegisteredProvider, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	p := s.providerLocked(providerID)
	if p == nil {
		return RegisteredProvider{}, false
	}
	return *p, true
}

func (s *Store) DeleteProvider(providerID string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	existing, ok := s.data.Providers[providerID]
	if !ok {
		return fmt.Errorf("服务商不存在")
	}
	delete(s.data.Providers, providerID)
	if err := s.saveLocked(); err != nil {
		s.data.Providers[providerID] = existing
		return fmt.Errorf("服务商删除未能保存")
	}
	return nil
}

// Only an unambiguous single-account, single-provider installation can auto-bind.
// Neither login order nor provider name ordering conveys consent to pay.
func (s *Store) DefaultActiveUserAndProvider() (PublicUser, RegisteredProvider, bool) {
	var zeroU PublicUser
	var zeroP RegisteredProvider
	now := time.Now().UnixMilli()

	s.mu.Lock()
	defer s.mu.Unlock()

	if s.desktop || len(s.data.Users) != 1 || len(s.data.Providers) != 1 {
		return zeroU, zeroP, false
	}
	var acct *UserAccount
	for _, sess := range s.data.Sessions {
		if now < sess.ExpiresMs {
			acct = s.data.Users[sess.UserID]
			break
		}
	}
	if acct == nil || acct.CreditBalance <= 0 {
		return zeroU, zeroP, false
	}

	for _, prov := range s.data.Providers {
		minReq := prov.BaseCreditsPerCall
		if minReq < 1 {
			minReq = 1
		}
		if acct.CreditBalance >= minReq {
			return acct.Public(), *prov, true
		}
	}
	return zeroU, zeroP, false
}
