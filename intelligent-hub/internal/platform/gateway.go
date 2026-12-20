package platform

import (
	"crypto/tls"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/providerbridge"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/transportpolicy"
)

type Gateway struct {
	engine          *hub.Engine
	bridge          *providerbridge.Manager
	store           *Store
	originAddr      string
	coreAddr        string
	hubID           string
	voiceDaemonURL  string
	voiceAdminToken string
	voiceClient     *http.Client
	creditIssuer    creditIssuer
	operatorID      string
	providerMu      sync.Mutex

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
		engine:          engine,
		bridge:          bridge,
		store:           store,
		originAddr:      originAddr,
		coreAddr:        coreAddr,
		hubID:           hubID,
		voiceDaemonURL:  voiceURL,
		voiceAdminToken: os.Getenv("MOT_VOICE_ADMIN_TOKEN"),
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
		_, _ = w.Write([]byte(g.page()))
	})

	mux.HandleFunc("/api/v1/health", func(w http.ResponseWriter, r *http.Request) {
		writeJSON(w, http.StatusOK, map[string]any{
			"ok":          true,
			"service":     "mot-commercial-platform",
			"origin_addr": g.originAddr,
			"core_addr":   g.coreAddr,
		})
	})

	g.authRoutes(mux)

	mux.HandleFunc("/api/v1/billing/topup", g.redeemCredit)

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
		if r.Method == http.MethodGet {
			if _, ok := g.requireUser(w, r); ok {
				writeJSON(w, http.StatusOK, map[string]any{"ok": true, "providers": g.store.ListProviders()})
			}
			return
		}
		if !g.startProviderChange(w, r) {
			return
		}
		defer g.providerMu.Unlock()
		switch r.Method {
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
			if !decodeObject(w, r, &req) {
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
		if !g.startProviderChange(w, r) {
			return
		}
		defer g.providerMu.Unlock()
		var req struct {
			ProviderID string `json:"provider_id"`
		}
		if !decodeObject(w, r, &req) {
			return
		}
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
		saved, saveErr := g.store.UpsertProvider(prov)
		if saveErr != nil {
			writeErr(w, http.StatusServiceUnavailable, "服务商探测状态未能保存")
			return
		}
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
		if !g.startProviderChange(w, r) {
			return
		}
		defer g.providerMu.Unlock()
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
		if !decodeObject(w, r, &req) {
			return
		}
		prov, ok := g.store.GetProvider(strings.TrimSpace(req.ProviderID))
		if !ok {
			writeErr(w, http.StatusNotFound, "服务商不存在")
			return
		}
		if !req.Clear && strings.TrimSpace(req.BaseURL) == "" {
			writeErr(w, http.StatusBadRequest, "需要明确的后置 AI 端点；清除配置请使用 clear")
			return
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
		saved, saveErr := g.store.UpsertProvider(prov)
		if saveErr != nil {
			writeErr(w, http.StatusServiceUnavailable, "服务商已应用配置，但平台状态未能保存，请重新探测")
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{
			"ok":       true,
			"provider": saved,
			"info":     info,
		})
	})

	mux.HandleFunc("/api/v1/games/summary", g.gameSummary)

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
			SlotID         string `json:"slot_id"`
			ProviderID     string `json:"provider_id"`
			PlannerMode    string `json:"planner_mode"`
			AllowProactive bool   `json:"allow_proactive"`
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
			AllowProactive:    req.AllowProactive,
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
			if errors.Is(errAttach, providerbridge.ErrSlotOwner) {
				writeErr(w, http.StatusForbidden, "该槽位不属于当前账户")
				return
			}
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
		user, ok := g.requireUser(w, r)
		if !ok {
			return
		}
		var req struct {
			SlotID string `json:"slot_id"`
		}
		if json.NewDecoder(r.Body).Decode(&req) != nil || strings.TrimSpace(req.SlotID) == "" {
			writeErr(w, http.StatusBadRequest, "slot_id required")
			return
		}
		if b, exists := g.bridge.GetBinding(req.SlotID); !exists || b.UserID != user.UserID {
			writeErr(w, http.StatusForbidden, "该槽位不属于当前账户")
			return
		}
		if err := g.bridge.DetachOwnedSlot(req.SlotID, user.UserID); err != nil {
			writeErr(w, http.StatusBadRequest, err.Error())
			return
		}
		g.setManuallyUnbound(req.SlotID, true)
		writeJSON(w, http.StatusOK, map[string]any{"ok": true, "slot_id": req.SlotID})
	})

	mux.HandleFunc("/api/v1/games/invoke", g.invokeCommand)

	mux.HandleFunc("/api/v1/games/decide-queue", g.decideQueue)

	g.voiceRoutes(mux)
	return mux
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
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(body)
}

func writeErr(w http.ResponseWriter, status int, msg string) {
	writeJSON(w, status, map[string]any{"ok": false, "error": msg})
}
