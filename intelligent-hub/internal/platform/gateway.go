package platform

import (
	"bytes"
	"context"
	"crypto/tls"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/providerbridge"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/transportpolicy"
)

type Gateway struct {
	engine         *hub.Engine
	bridge         *providerbridge.Manager
	store          *Store
	originAddr     string
	coreAddr       string
	hubID          string
	voiceDaemonURL string
	voiceClient    *http.Client

	unbindMu        sync.Mutex
	manuallyUnbound map[string]bool
}

func NewGateway(engine *hub.Engine, bridge *providerbridge.Manager, store *Store, originAddr, coreAddr, hubID string) *Gateway {
	if hubID == "" {
		hubID = "mot-commercial-gateway"
	}
	voiceURL := strings.TrimRight(strings.TrimSpace(os.Getenv("MOT_VOICE_DAEMON_URL")), "/")
	if voiceURL == "" {
		voiceURL = "http://127.0.0.1:19450"
	}
	return &Gateway{
		engine:         engine,
		bridge:         bridge,
		store:          store,
		originAddr:     originAddr,
		coreAddr:       coreAddr,
		hubID:          hubID,
		voiceDaemonURL: voiceURL,
		voiceClient: &http.Client{
			Timeout: 10 * time.Second,
			Transport: &http.Transport{
				Proxy:               nil,
				TLSClientConfig:     &tls.Config{MinVersion: tls.VersionTLS13},
				MaxIdleConns:        32,
				MaxIdleConnsPerHost: 16,
				IdleConnTimeout:     90 * time.Second,
			},
			CheckRedirect: transportpolicy.RejectRedirect,
		},
		manuallyUnbound: make(map[string]bool),
	}
}

func (g *Gateway) isManuallyUnbound(slotID string) bool {
	g.unbindMu.Lock()
	defer g.unbindMu.Unlock()
	return g.manuallyUnbound[slotID]
}

func (g *Gateway) setManuallyUnbound(slotID string, val bool) {
	g.unbindMu.Lock()
	defer g.unbindMu.Unlock()
	if val {
		g.manuallyUnbound[slotID] = true
	} else {
		delete(g.manuallyUnbound, slotID)
	}
}

func (g *Gateway) StartMeteringWorker(stopCh <-chan struct{}) {
	lifecycleWake, unsubLifecycle := g.engine.SubscribeLifecycleWake()
	activityWake, unsubActivity := g.bridge.SubscribeActivityWake()
	go func() {
		defer unsubLifecycle()
		defer unsubActivity()
		ticker := time.NewTicker(1200 * time.Millisecond)
		defer ticker.Stop()
		for {
			select {
			case <-stopCh:
				return
			default:
			}
			g.runMeteringPass()
			select {
			case <-stopCh:
				return
			case <-lifecycleWake:
			case <-activityWake:
			case <-ticker.C:
			}
		}
	}()
}

func (g *Gateway) runMeteringPass() {
	// Auto-bind incoming online slots unless the active user explicitly unbound them.
	if user, prov, ok := g.store.DefaultActiveUserAndProvider(); ok {
		for _, sl := range providerbridge.InspectOnlineSlots(g.engine) {
			if !sl.PlayerOnline || g.isManuallyUnbound(sl.SlotID) || g.bridge.HasLiveBinding(sl.SlotID) {
				continue
			}
			_, _ = g.bridge.AttachSlot(providerbridge.AttachRequest{
				SlotID:            sl.SlotID,
				TenantID:          user.UserID,
				UserID:            user.UserID,
				ProviderID:        prov.ProviderID,
				ProviderURL:       prov.BaseURL,
				ProviderAPIKey:    prov.APIKey,
				AllowInsecureHTTP: prov.AllowInsecureHTTP,
				HubID:             g.hubID,
				CoreID:            prov.ProviderID,
				CoreToken:         prov.ProviderID,
				PlannerMode:       prov.PlannerMode,
			})
		}
	}

	for _, b := range g.bridge.ListBindings() {
		if b.UserID == "" {
			continue
		}
		acts, liveB, err := g.bridge.ReadNewActivities(b.SlotID)
		if err != nil || liveB == nil || len(acts) == 0 {
			continue
		}
		for _, act := range acts {
			_, _, exhausted, errCharge := g.store.ChargeUsage(
				liveB.UserID,
				liveB.ProviderID,
				liveB.SlotID,
				liveB.ProviderSessionID,
				act.Seq,
				act.Usage,
				act.IntentSummary,
			)
			if errCharge != nil {
				break // Preserve the cursor so the same activity is retried.
			}
			g.bridge.AcknowledgeActivity(liveB.SlotID, liveB.ProviderSessionID, act.Seq)
			if exhausted {
				_ = g.bridge.SetSlotState(liveB.SlotID, "suspended")
			}
		}
	}
}

func (g *Gateway) Handler() http.Handler {
	mux := http.NewServeMux()

	mux.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/" {
			http.NotFound(w, r)
			return
		}
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		w.Header().Set("X-Frame-Options", "DENY")
		w.Header().Set("X-Content-Type-Options", "nosniff")
		_, _ = w.Write([]byte(RenderPlatformHTML(g.originAddr, g.coreAddr)))
	})

	mux.HandleFunc("/api/v1/health", func(w http.ResponseWriter, r *http.Request) {
		writeJSON(w, http.StatusOK, map[string]any{
			"ok":          true,
			"service":     "mot-commercial-platform",
			"origin_addr": g.originAddr,
			"core_addr":   g.coreAddr,
		})
	})

	mux.HandleFunc("/api/v1/auth/register", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPost {
			writeErr(w, http.StatusMethodNotAllowed, "POST required")
			return
		}
		var req struct {
			Username    string `json:"username"`
			Password    string `json:"password"`
			DisplayName string `json:"display_name"`
		}
		if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
			writeErr(w, http.StatusBadRequest, "invalid JSON")
			return
		}
		user, tok, err := g.store.Register(req.Username, req.Password, req.DisplayName)
		if err != nil {
			writeErr(w, http.StatusBadRequest, err.Error())
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{"ok": true, "user": user, "token": tok})
	})

	mux.HandleFunc("/api/v1/auth/login", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPost {
			writeErr(w, http.StatusMethodNotAllowed, "POST required")
			return
		}
		var req struct {
			Username string `json:"username"`
			Password string `json:"password"`
		}
		if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
			writeErr(w, http.StatusBadRequest, "invalid JSON")
			return
		}
		user, tok, err := g.store.Login(req.Username, req.Password)
		if err != nil {
			writeErr(w, http.StatusUnauthorized, err.Error())
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{"ok": true, "user": user, "token": tok})
	})

	mux.HandleFunc("/api/v1/auth/logout", func(w http.ResponseWriter, r *http.Request) {
		tok := extractBearer(r)
		if tok != "" {
			g.store.Logout(tok)
		}
		writeJSON(w, http.StatusOK, map[string]any{"ok": true})
	})

	mux.HandleFunc("/api/v1/auth/me", func(w http.ResponseWriter, r *http.Request) {
		user, ok := g.requireUser(w, r)
		if !ok {
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{"ok": true, "user": user})
	})

	mux.HandleFunc("/api/v1/billing/topup", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPost {
			writeErr(w, http.StatusMethodNotAllowed, "POST required")
			return
		}
		user, ok := g.requireUser(w, r)
		if !ok {
			return
		}
		var req struct {
			Amount int64  `json:"amount"`
			Note   string `json:"note"`
		}
		if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
			writeErr(w, http.StatusBadRequest, "invalid JSON")
			return
		}
		updated, entry, err := g.store.TopUp(user.UserID, req.Amount, req.Note)
		if err != nil {
			writeErr(w, http.StatusBadRequest, err.Error())
			return
		}
		// Automatically resume any bindings suspended due to zero balance
		for _, b := range g.bridge.ListBindings() {
			if b.UserID == user.UserID && b.State == "suspended" && updated.CreditBalance > 0 {
				_ = g.bridge.SetSlotState(b.SlotID, "active")
			}
		}
		writeJSON(w, http.StatusOK, map[string]any{"ok": true, "user": updated, "entry": entry})
	})

	mux.HandleFunc("/api/v1/billing/ledger", func(w http.ResponseWriter, r *http.Request) {
		user, ok := g.requireUser(w, r)
		if !ok {
			return
		}
		freshUser, _ := g.store.GetUser(user.UserID)
		writeJSON(w, http.StatusOK, map[string]any{
			"ok":     true,
			"user":   freshUser,
			"ledger": g.store.ListUserLedger(user.UserID, 80),
		})
	})

	mux.HandleFunc("/api/v1/providers", func(w http.ResponseWriter, r *http.Request) {
		_, ok := g.requireUser(w, r)
		if !ok {
			return
		}
		switch r.Method {
		case http.MethodGet:
			writeJSON(w, http.StatusOK, map[string]any{"ok": true, "providers": g.store.ListProviders()})
		case http.MethodPost:
			var req struct {
				ProviderID         string `json:"provider_id"`
				Name               string `json:"name"`
				BaseURL            string `json:"base_url"`
				APIKey             string `json:"api_key"`
				AllowInsecureHTTP  bool   `json:"allow_insecure_http"`
				PlannerMode        string `json:"planner_mode"`
				BaseCreditsPerCall *int64 `json:"base_credits_per_call"`
				CreditsPer1KTokens *int64 `json:"credits_per_1k_tokens"`
			}
			if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
				writeErr(w, http.StatusBadRequest, "invalid JSON")
				return
			}
			info, probeErr := g.bridge.ProbeProvider(req.BaseURL, req.APIKey, req.AllowInsecureHTTP)
			pid := strings.TrimSpace(req.ProviderID)
			if pid == "" && probeErr == nil {
				pid = info.ProviderID
			}
			if pid == "" {
				writeErr(w, http.StatusBadRequest, fmt.Sprintf("探测服务商失败且未提供 provider_id: %v", probeErr))
				return
			}
			name := strings.TrimSpace(req.Name)
			if name == "" && probeErr == nil {
				name = info.ProviderName
			}
			if name == "" {
				name = pid
			}
			baseRate := int64(2)
			tokRate := int64(5)
			if probeErr == nil {
				baseRate = info.Pricing.BaseCreditsPerCall
				tokRate = info.Pricing.CreditsPer1KTokens
			}
			if req.BaseCreditsPerCall != nil {
				baseRate = *req.BaseCreditsPerCall
			}
			if req.CreditsPer1KTokens != nil {
				tokRate = *req.CreditsPer1KTokens
			}
			planner := strings.TrimSpace(req.PlannerMode)
			if planner == "" && probeErr == nil {
				planner = info.PlannerMode
			}
			saved, err := g.store.UpsertProvider(RegisteredProvider{
				ProviderID:         pid,
				Name:               name,
				BaseURL:            strings.TrimRight(strings.TrimSpace(req.BaseURL), "/"),
				APIKey:             req.APIKey,
				AllowInsecureHTTP:  req.AllowInsecureHTTP,
				PlannerMode:        planner,
				BaseCreditsPerCall: baseRate,
				CreditsPer1KTokens: tokRate,
				AIConfigured:       probeErr == nil && info.AIConfigured,
				AIModel:            info.AIModel,
				Online:             probeErr == nil,
			})
			if err != nil {
				writeErr(w, http.StatusBadRequest, err.Error())
				return
			}
			writeJSON(w, http.StatusOK, map[string]any{
				"ok":          true,
				"provider":    saved,
				"probe_error": errString(probeErr),
			})
		case http.MethodDelete:
			pid := strings.TrimSpace(r.URL.Query().Get("provider_id"))
			if pid == "" {
				writeErr(w, http.StatusBadRequest, "provider_id required")
				return
			}
			if err := g.store.DeleteProvider(pid); err != nil {
				writeErr(w, http.StatusBadRequest, err.Error())
				return
			}
			writeJSON(w, http.StatusOK, map[string]any{"ok": true})
		default:
			writeErr(w, http.StatusMethodNotAllowed, "method not allowed")
		}
	})

	mux.HandleFunc("/api/v1/providers/probe", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPost {
			writeErr(w, http.StatusMethodNotAllowed, "POST required")
			return
		}
		if _, ok := g.requireUser(w, r); !ok {
			return
		}
		var req struct {
			ProviderID string `json:"provider_id"`
		}
		_ = json.NewDecoder(r.Body).Decode(&req)
		prov, ok := g.store.GetProvider(req.ProviderID)
		if !ok {
			writeErr(w, http.StatusNotFound, "服务商不存在")
			return
		}
		info, err := g.bridge.ProbeProvider(prov.BaseURL, prov.APIKey, prov.AllowInsecureHTTP)
		prov.Online = err == nil
		if err == nil {
			prov.AIConfigured = info.AIConfigured
			prov.AIModel = info.AIModel
		}
		saved, _ := g.store.UpsertProvider(prov)
		writeJSON(w, http.StatusOK, map[string]any{
			"ok":          err == nil,
			"provider":    saved,
			"info":        info,
			"probe_error": errString(err),
		})
	})

	mux.HandleFunc("/api/v1/providers/config-ai", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPost {
			writeErr(w, http.StatusMethodNotAllowed, "POST required")
			return
		}
		if _, ok := g.requireUser(w, r); !ok {
			return
		}
		var req struct {
			ProviderID      string `json:"provider_id"`
			BaseURL         string `json:"base_url"`
			APIKey          string `json:"api_key"`
			KeepExistingKey bool   `json:"keep_existing_key"`
			Model           string `json:"model"`
			RequestProfile  string `json:"request_profile"`
			APIStyle        string `json:"api_style"`
			PlannerMode     string `json:"planner_mode"`
			Verify          bool   `json:"verify"`
			Clear           bool   `json:"clear"`
		}
		if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
			writeErr(w, http.StatusBadRequest, "invalid JSON")
			return
		}
		prov, ok := g.store.GetProvider(strings.TrimSpace(req.ProviderID))
		if !ok {
			list := g.store.ListProviders()
			if len(list) == 0 {
				writeErr(w, http.StatusNotFound, "服务商不存在")
				return
			}
			prov = list[0]
		}
		payload := map[string]any{
			"base_url":          req.BaseURL,
			"api_key":           req.APIKey,
			"keep_existing_key": req.KeepExistingKey,
			"model":             req.Model,
			"request_profile":   req.RequestProfile,
			"api_style":         req.APIStyle,
			"planner_mode":      req.PlannerMode,
			"verify":            req.Verify,
			"clear":             req.Clear,
		}
		info, err := g.bridge.ConfigureProviderAI(prov.BaseURL, prov.APIKey, prov.AllowInsecureHTTP, payload)
		if err != nil {
			writeErr(w, http.StatusBadGateway, err.Error())
			return
		}
		prov.Online = true
		prov.AIConfigured = info.AIConfigured
		prov.AIModel = info.AIModel
		if info.PlannerMode != "" {
			prov.PlannerMode = info.PlannerMode
		}
		saved, _ := g.store.UpsertProvider(prov)
		writeJSON(w, http.StatusOK, map[string]any{
			"ok":       true,
			"provider": saved,
			"info":     info,
		})
	})

	mux.HandleFunc("/api/v1/games/summary", func(w http.ResponseWriter, r *http.Request) {
		user, ok := g.requireUser(w, r)
		if !ok {
			return
		}
		freshUser, _ := g.store.GetUser(user.UserID)
		allBindings := g.bridge.ListBindings()
		userBindings := make([]providerbridge.SlotBinding, 0)
		for _, b := range allBindings {
			if b.UserID == user.UserID || b.UserID == "" {
				userBindings = append(userBindings, b)
			}
		}
		dash := g.engine.SnapshotDashboardStatus()
		writeJSON(w, http.StatusOK, map[string]any{
			"ok":          true,
			"user":        freshUser,
			"origin_addr": g.originAddr,
			"core_addr":   g.coreAddr,
			"slots":       providerbridge.InspectStandardizedSlots(g.engine),
			"bindings":    userBindings,
			"pending":     g.engine.Consent().SnapshotPending(),
			"audit_log":   dash["audit_log"],
		})
	})

	mux.HandleFunc("/api/v1/games/bind", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPost {
			writeErr(w, http.StatusMethodNotAllowed, "POST required")
			return
		}
		user, ok := g.requireUser(w, r)
		if !ok {
			return
		}
		var req struct {
			SlotID      string `json:"slot_id"`
			ProviderID  string `json:"provider_id"`
			PlannerMode string `json:"planner_mode"`
		}
		if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
			writeErr(w, http.StatusBadRequest, "invalid JSON")
			return
		}
		prov, _, errCheck := g.store.CheckBalanceForProvider(user.UserID, req.ProviderID)
		if errCheck != nil {
			status := http.StatusBadRequest
			if strings.HasPrefix(errCheck.Error(), "insufficient_credits") {
				status = http.StatusPaymentRequired
			}
			writeErr(w, status, errCheck.Error())
			return
		}
		planner := strings.TrimSpace(req.PlannerMode)
		if planner == "" {
			planner = prov.PlannerMode
		}
		binding, errAttach := g.bridge.AttachSlot(providerbridge.AttachRequest{
			SlotID:            req.SlotID,
			TenantID:          user.UserID,
			UserID:            user.UserID,
			ProviderID:        prov.ProviderID,
			ProviderURL:       prov.BaseURL,
			ProviderAPIKey:    prov.APIKey,
			AllowInsecureHTTP: prov.AllowInsecureHTTP,
			HubID:             g.hubID,
			CoreID:            prov.ProviderID,
			CoreToken:         prov.ProviderID,
			PlannerMode:       planner,
		})
		if errAttach != nil {
			writeErr(w, http.StatusBadGateway, errAttach.Error())
			return
		}
		g.setManuallyUnbound(req.SlotID, false)
		writeJSON(w, http.StatusOK, map[string]any{"ok": true, "binding": binding})
	})

	mux.HandleFunc("/api/v1/games/unbind", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPost {
			writeErr(w, http.StatusMethodNotAllowed, "POST required")
			return
		}
		if _, ok := g.requireUser(w, r); !ok {
			return
		}
		var req struct {
			SlotID string `json:"slot_id"`
		}
		_ = json.NewDecoder(r.Body).Decode(&req)
		g.setManuallyUnbound(req.SlotID, true)
		if err := g.bridge.DetachSlot(req.SlotID); err != nil {
			writeErr(w, http.StatusBadRequest, err.Error())
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{"ok": true, "slot_id": req.SlotID})
	})

	mux.HandleFunc("/api/v1/games/invoke", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPost {
			writeErr(w, http.StatusMethodNotAllowed, "POST required")
			return
		}
		user, ok := g.requireUser(w, r)
		if !ok {
			return
		}
		var req struct {
			SlotID  string `json:"slot_id"`
			Command string `json:"command"`
		}
		if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
			writeErr(w, http.StatusBadRequest, "invalid JSON")
			return
		}
		binding, exists := g.bridge.GetBinding(req.SlotID)
		if !exists {
			writeErr(w, http.StatusBadRequest, "该游戏槽位尚未绑定任何伴玩服务商")
			return
		}
		if _, _, errCheck := g.store.CheckBalanceForProvider(user.UserID, binding.ProviderID); errCheck != nil {
			status := http.StatusBadRequest
			if strings.HasPrefix(errCheck.Error(), "insufficient_credits") {
				status = http.StatusPaymentRequired
			}
			writeErr(w, status, errCheck.Error())
			return
		}
		if binding.State == "suspended" {
			_ = g.bridge.SetSlotState(req.SlotID, "active")
		}

		res, errInv := g.bridge.InvokeSlot(req.SlotID, req.Command, "player_command")
		if errInv != nil {
			writeErr(w, http.StatusBadGateway, errInv.Error())
			return
		}

		billEntry, updatedUser, exhausted, billErr := g.store.ChargeUsage(
			user.UserID,
			binding.ProviderID,
			binding.SlotID,
			res.ProviderSessionID,
			res.ActivitySeq,
			res.Usage,
			res.IntentSummary,
		)
		if billErr != nil {
			// Execution already happened. Return its receipt and do not invite re-invocation.
			writeJSON(w, http.StatusOK, map[string]any{
				"ok": true, "result": res, "billing_pending": true,
				"billing_error": "计费尚未确认，请勿重复提交同一指令",
			})
			return
		}
		if exhausted {
			_ = g.bridge.SetSlotState(req.SlotID, "suspended")
		}

		writeJSON(w, http.StatusOK, map[string]any{
			"ok":      true,
			"result":  res,
			"billing": billEntry,
			"user":    updatedUser,
		})
	})

	mux.HandleFunc("/api/v1/games/decide-queue", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPost {
			writeErr(w, http.StatusMethodNotAllowed, "POST required")
			return
		}
		if _, ok := g.requireUser(w, r); !ok {
			return
		}
		var body struct {
			SessionID   string `json:"session_id"`
			QueueID     string `json:"queue_id"`
			QueueDigest string `json:"queue_digest"`
			Fingerprint string `json:"fingerprint"`
			Approved    bool   `json:"approved"`
		}
		if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
			writeErr(w, http.StatusBadRequest, "invalid JSON")
			return
		}
		if gErr := g.engine.OnTrustedConfirmationResult(body.SessionID, body.QueueID, body.QueueDigest, body.Fingerprint, body.Approved); gErr != nil {
			writeErr(w, gErr.HTTPStatus, gErr.Message)
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{"ok": true})
	})

	mux.HandleFunc("/api/v1/voice/status", func(w http.ResponseWriter, r *http.Request) {
		if _, ok := g.requireUser(w, r); !ok {
			return
		}
		if r.Method != http.MethodGet {
			writeErr(w, http.StatusMethodNotAllowed, "GET required")
			return
		}
		g.proxyVoiceDaemon(r.Context(), w, http.MethodGet, "/voice/v1/status?since_seq=18446744073709551615", nil)
	})

	mux.HandleFunc("/api/v1/voice/config", func(w http.ResponseWriter, r *http.Request) {
		if _, ok := g.requireUser(w, r); !ok {
			return
		}
		if r.Method == http.MethodGet {
			g.proxyVoiceDaemon(r.Context(), w, http.MethodGet, "/voice/v1/config", nil)
			return
		}
		if r.Method != http.MethodPost {
			writeErr(w, http.StatusMethodNotAllowed, "GET or POST required")
			return
		}
		if raw, ok := readVoiceRequestBody(w, r); ok {
			g.proxyVoiceDaemon(r.Context(), w, http.MethodPost, "/voice/v1/config", raw)
		}
	})

	mux.HandleFunc("/api/v1/voice/mode", func(w http.ResponseWriter, r *http.Request) {
		if _, ok := g.requireUser(w, r); !ok {
			return
		}
		if r.Method != http.MethodPost {
			writeErr(w, http.StatusMethodNotAllowed, "POST required")
			return
		}
		if raw, ok := readVoiceRequestBody(w, r); ok {
			g.proxyVoiceDaemon(r.Context(), w, http.MethodPost, "/voice/v1/mode", raw)
		}
	})

	return mux
}

func readVoiceRequestBody(w http.ResponseWriter, r *http.Request) ([]byte, bool) {
	raw, err := io.ReadAll(http.MaxBytesReader(w, r.Body, 1<<20))
	var tooLarge *http.MaxBytesError
	switch {
	case errors.As(err, &tooLarge):
		writeErr(w, http.StatusRequestEntityTooLarge, "voice request too large")
	case err != nil:
		writeErr(w, http.StatusBadRequest, "failed reading request body")
	case !json.Valid(raw) || !bytes.HasPrefix(bytes.TrimSpace(raw), []byte("{")):
		writeErr(w, http.StatusBadRequest, "voice request must be a JSON object")
	default:
		return raw, true
	}
	return nil, false
}

func (g *Gateway) proxyVoiceDaemon(ctx context.Context, w http.ResponseWriter, method, targetPath string, body []byte) {
	base, err := url.Parse(g.voiceDaemonURL)
	if err != nil || base.User != nil || !transportpolicy.IsLoopbackHost(base.Hostname()) ||
		(base.Scheme != "http" && base.Scheme != "https") || base.Path != "" || base.RawQuery != "" ||
		base.ForceQuery || base.Fragment != "" {
		writeErr(w, http.StatusBadGateway, "invalid local voice daemon origin")
		return
	}
	var reader io.Reader
	if len(body) > 0 {
		reader = bytes.NewReader(body)
	}
	req, err := http.NewRequestWithContext(ctx, method, g.voiceDaemonURL+targetPath, reader)
	if err != nil {
		writeErr(w, http.StatusInternalServerError, err.Error())
		return
	}
	if len(body) > 0 {
		req.Header.Set("Content-Type", "application/json")
	}
	resp, err := g.voiceClient.Do(req)
	if err != nil {
		writeJSON(w, http.StatusOK, map[string]any{
			"ok":           false,
			"voice_online": false,
			"error":        "本地语音引擎 mot-voiced (" + g.voiceDaemonURL + ") 未在线: " + err.Error(),
		})
		return
	}
	defer resp.Body.Close()
	const maxVoiceResponse = 2 << 20
	raw, err := io.ReadAll(io.LimitReader(resp.Body, maxVoiceResponse+1))
	if err != nil || len(raw) > maxVoiceResponse || !json.Valid(raw) {
		writeErr(w, http.StatusBadGateway, "invalid voice daemon response")
		return
	}
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.WriteHeader(resp.StatusCode)
	_, _ = w.Write(raw)
}

func (g *Gateway) requireUser(w http.ResponseWriter, r *http.Request) (PublicUser, bool) {
	tok := extractBearer(r)
	user, ok := g.store.Authenticate(tok)
	if !ok {
		writeErr(w, http.StatusUnauthorized, "请先登录商业化聚合平台账户")
		return PublicUser{}, false
	}
	return user, true
}

func extractBearer(r *http.Request) string {
	auth := strings.TrimSpace(r.Header.Get("Authorization"))
	if strings.HasPrefix(auth, "Bearer ") || strings.HasPrefix(auth, "bearer ") {
		return strings.TrimSpace(auth[7:])
	}
	return ""
}

func errString(err error) any {
	if err == nil {
		return nil
	}
	return err.Error()
}

func writeJSON(w http.ResponseWriter, status int, body any) {
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(body)
}

func writeErr(w http.ResponseWriter, status int, msg string) {
	writeJSON(w, status, map[string]any{"ok": false, "error": msg})
}
