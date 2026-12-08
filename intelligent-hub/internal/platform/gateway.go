package platform

import (
	"encoding/json"
	"fmt"
	"net/http"
	"strings"
	"sync"
	"time"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/providerbridge"
)

type Gateway struct {
	engine     *hub.Engine
	bridge     *providerbridge.Manager
	store      *Store
	originAddr string
	coreAddr   string
	hubID      string

	unbindMu        sync.Mutex
	manuallyUnbound map[string]bool
}

func NewGateway(engine *hub.Engine, bridge *providerbridge.Manager, store *Store, originAddr, coreAddr, hubID string) *Gateway {
	if hubID == "" {
		hubID = "mot-commercial-gateway"
	}
	return &Gateway{
		engine:          engine,
		bridge:          bridge,
		store:           store,
		originAddr:      originAddr,
		coreAddr:        coreAddr,
		hubID:           hubID,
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
	go func() {
		ticker := time.NewTicker(400 * time.Millisecond)
		defer ticker.Stop()
		for {
			select {
			case <-stopCh:
				return
			case <-ticker.C:
				// Auto-bind incoming online slots for the active logged-in user unless explicitly unbound
				if user, prov, ok := g.store.DefaultActiveUserAndProvider(); ok {
					slots := providerbridge.InspectStandardizedSlots(g.engine)
					for _, sl := range slots {
						if !sl.PlayerOnline || g.isManuallyUnbound(sl.SlotID) {
							continue
						}
						if _, bound := g.bridge.GetBinding(sl.SlotID); !bound {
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
				}

				bindings := g.bridge.ListBindings()
				for _, b := range bindings {
					if b.UserID == "" {
						continue
					}
					acts, liveB, err := g.bridge.DrainNewActivities(b.SlotID)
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
						if errCharge == nil && exhausted {
							_ = g.bridge.SetSlotState(liveB.SlotID, "suspended")
						}
					}
				}
			}
		}
	}()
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

		billEntry, updatedUser, exhausted, _ := g.store.ChargeUsage(
			user.UserID,
			binding.ProviderID,
			binding.SlotID,
			res.ProviderSessionID,
			res.ActivitySeq,
			res.Usage,
			res.IntentSummary,
		)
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
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(body)
}

func writeErr(w http.ResponseWriter, status int, msg string) {
	writeJSON(w, status, map[string]any{"ok": false, "error": msg})
}
