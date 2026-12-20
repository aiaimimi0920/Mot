package providerbridge

import (
	"bufio"
	"bytes"
	"context"
	"crypto/tls"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/jcs"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/relay"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/transportpolicy"
)

type ProviderPricing struct {
	BaseCreditsPerCall int64 `json:"base_credits_per_call"`
	CreditsPer1KTokens int64 `json:"credits_per_1k_tokens"`
}

type ProviderInfo struct {
	OK               bool            `json:"ok"`
	ProviderID       string          `json:"provider_id"`
	ProviderName     string          `json:"provider_name"`
	G2AVersion       string          `json:"g2a_version"`
	RuleNeutral      bool            `json:"rule_neutral,omitempty"`
	PlannerMode      string          `json:"planner_mode"`
	AIConfigured     bool            `json:"ai_configured"`
	AIModel          *string         `json:"ai_model"`
	AIBaseURL        *string         `json:"ai_base_url,omitempty"`
	AIRequestProfile *string         `json:"ai_request_profile,omitempty"`
	AIAPIStyle       *string         `json:"ai_api_style,omitempty"`
	AIHasKey         bool            `json:"ai_has_key,omitempty"`
	ActiveSessions   int             `json:"active_sessions"`
	ConnectedHubs    int             `json:"connected_hubs"`
	Pricing          ProviderPricing `json:"pricing"`
}

type UsageMetrics struct {
	PromptTokens     int64  `json:"prompt_tokens"`
	CompletionTokens int64  `json:"completion_tokens"`
	TotalTokens      int64  `json:"total_tokens"`
	Model            string `json:"model"`
	Planner          string `json:"planner"`
	BillableCalls    int64  `json:"billable_calls"`
}

type InvokeResult struct {
	Replayed          bool                `json:"-"`
	ProviderSessionID string              `json:"provider_session_id"`
	G2ASessionID      string              `json:"g2a_session_id"`
	GoalID            string              `json:"goal_id,omitempty"`
	RoundsExecuted    int                 `json:"rounds_executed"`
	ActivitySeq       uint64              `json:"activity_seq"`
	Trigger           string              `json:"trigger"`
	IntentSummary     string              `json:"intent_summary"`
	PlanSummary       string              `json:"plan_summary,omitempty"`
	GoalStatus        string              `json:"goal_status"`
	ReplyText         *string             `json:"reply_text"`
	Steps             []model.QueueStep   `json:"steps"`
	QueueID           *string             `json:"queue_id"`
	QueueState        *string             `json:"queue_state"`
	StepReceipts      []model.StepReceipt `json:"step_receipts"`
	ChatDelivered     bool                `json:"chat_delivered"`
	Usage             UsageMetrics        `json:"usage"`
}

type ActivityRecord struct {
	Seq           uint64       `json:"seq"`
	TimestampMs   int64        `json:"timestamp_ms"`
	Trigger       string       `json:"trigger"`
	IntentSummary string       `json:"intent_summary"`
	GoalStatus    string       `json:"goal_status"`
	QueueID       *string      `json:"queue_id"`
	QueueState    *string      `json:"queue_state"`
	ReplyText     *string      `json:"reply_text"`
	StepsCount    int          `json:"steps_count"`
	Usage         UsageMetrics `json:"usage"`
}

type StandardizedSlotSummary struct {
	SlotID           string                     `json:"slot_id"`
	RoleKind         string                     `json:"role_kind"`
	BillingMode      string                     `json:"billing_mode"`
	PlayerID         string                     `json:"player_id"`
	GameInstanceID   string                     `json:"game_instance_id"`
	PlayerOnline     bool                       `json:"player_online"`
	Epoch            int64                      `json:"epoch"`
	Rev              int64                      `json:"rev"`
	StateBrief       map[string]any             `json:"state_brief"`
	ActiveMethods    []model.ActiveMethodGrant  `json:"active_methods"`
	Capabilities     []model.CapabilityEntry    `json:"capabilities"`
	RecentExecutions []model.OriginExecuteReply `json:"recent_executions"`
}

type SlotBinding struct {
	ProactiveEnabled  bool   `json:"proactive_enabled"`
	SlotID            string `json:"slot_id"`
	TenantID          string `json:"tenant_id"`
	UserID            string `json:"user_id,omitempty"`
	ProviderID        string `json:"provider_id"`
	ProviderURL       string `json:"provider_url"`
	ProviderAPIKey    string `json:"-"`
	RelayToken        string `json:"-"`
	AllowInsecureHTTP bool   `json:"allow_insecure_http"`
	HubID             string `json:"hub_id"`
	CoreID            string `json:"core_id"`
	CoreToken         string `json:"-"`
	ProviderSessionID string `json:"provider_session_id"`
	G2ASessionID      string `json:"g2a_session_id"`
	PlannerMode       string `json:"planner_mode"`
	State             string `json:"state"`
	LastMeteredSeq    uint64 `json:"last_metered_seq"`
	MeteringError     string `json:"metering_error,omitempty"`
	requestedPlanner  string
	validatedThrough  uint64
	reconcileThrough  uint64
	CreatedMs         int64 `json:"created_ms"`
}

type AttachRequest struct {
	AllowProactive    bool
	OnlyIfMissing     bool
	SlotID            string
	TenantID          string
	UserID            string
	ProviderID        string
	ProviderURL       string
	ProviderAPIKey    string
	RelayToken        string
	AllowInsecureHTTP bool
	HubID             string
	CoreID            string
	CoreToken         string
	PlannerMode       string
}

type Manager struct {
	engine       *hub.Engine
	coreHandler  http.Handler
	httpClient   *http.Client
	activityWake hub.WakeBroadcaster

	mu       sync.Mutex
	tunnels  map[tunnelKey]*activeTunnel
	bindings map[string]*SlotBinding // slot_id -> binding
	changes  map[string]*slotChange
	closed   bool
}

func NewManager(engine *hub.Engine, coreHandler http.Handler) *Manager {
	tr := &http.Transport{
		Proxy:               nil,
		TLSClientConfig:     &tls.Config{MinVersion: tls.VersionTLS13},
		MaxIdleConns:        64,
		MaxIdleConnsPerHost: 32,
		IdleConnTimeout:     90 * time.Second,
	}
	return &Manager{
		engine:      engine,
		coreHandler: coreHandler,
		httpClient: &http.Client{
			Timeout:       180 * time.Second,
			Transport:     tr,
			CheckRedirect: transportpolicy.RejectRedirect,
		},
		tunnels:  make(map[tunnelKey]*activeTunnel),
		bindings: make(map[string]*SlotBinding),
		changes:  make(map[string]*slotChange),
	}
}

func (m *Manager) Close() {
	m.mu.Lock()
	m.closed = true
	bindings := make([]*SlotBinding, 0, len(m.bindings))
	for _, b := range m.bindings {
		bindings = append(bindings, b)
	}
	tunnels := make([]*activeTunnel, 0, len(m.tunnels))
	for _, t := range m.tunnels {
		tunnels = append(tunnels, t)
	}
	m.bindings = make(map[string]*SlotBinding)
	m.tunnels = make(map[tunnelKey]*activeTunnel)
	m.mu.Unlock()

	for _, b := range bindings {
		_ = m.deleteProviderSession(b)
	}
	for _, t := range tunnels {
		t.cancel()
	}
}

// SubscribeActivityWake signals after a relayed queue or chat operation settles.
func (m *Manager) SubscribeActivityWake() (<-chan struct{}, func()) {
	return m.activityWake.Subscribe()
}

func validateProviderURL(rawURL, token string, allowInsecureHTTP bool) (string, error) {
	clean := strings.TrimRight(strings.TrimSpace(rawURL), "/")
	if allowInsecureHTTP {
		u, err := url.Parse(clean)
		if err != nil || u.Hostname() == "" || u.User != nil || u.Fragment != "" ||
			(u.Scheme != "http" && u.Scheme != "https") {
			return "", fmt.Errorf("provider URL must be valid http(s) URL")
		}
		return clean, nil
	}
	if err := transportpolicy.ValidateEndpoint(clean, token); err != nil {
		return "", err
	}
	return clean, nil
}

func (m *Manager) ProbeProvider(baseURL, apiKey string, allowInsecureHTTP bool) (ProviderInfo, error) {
	var info ProviderInfo
	clean, err := validateProviderURL(baseURL, apiKey, allowInsecureHTTP)
	if err != nil {
		return info, err
	}
	req, err := http.NewRequest(http.MethodGet, clean+"/mot/v1/info", nil)
	if err != nil {
		return info, err
	}
	if strings.TrimSpace(apiKey) != "" {
		req.Header.Set("Authorization", "Bearer "+strings.TrimSpace(apiKey))
	}
	resp, err := m.httpClient.Do(req)
	if err != nil {
		return info, err
	}
	defer resp.Body.Close()
	raw, err := io.ReadAll(io.LimitReader(resp.Body, 1<<20))
	if err != nil {
		return info, err
	}
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		return info, fmt.Errorf("provider returned HTTP %d: %s", resp.StatusCode, strings.TrimSpace(string(raw)))
	}
	if err := json.Unmarshal(raw, &info); err != nil {
		return info, err
	}
	return info, nil
}

func (m *Manager) ConfigureProviderAI(baseURL, apiKey string, allowInsecureHTTP bool, payload map[string]any) (ProviderInfo, error) {
	var info ProviderInfo
	clean, err := validateProviderURL(baseURL, apiKey, allowInsecureHTTP)
	if err != nil {
		return info, err
	}
	bodyBytes, err := json.Marshal(payload)
	if err != nil {
		return info, err
	}
	req, err := http.NewRequest(http.MethodPost, clean+"/mot/v1/config/ai", bytes.NewReader(bodyBytes))
	if err != nil {
		return info, err
	}
	req.Header.Set("Content-Type", "application/json")
	if strings.TrimSpace(apiKey) != "" {
		req.Header.Set("Authorization", "Bearer "+strings.TrimSpace(apiKey))
	}
	resp, err := m.httpClient.Do(req)
	if err != nil {
		return info, err
	}
	defer resp.Body.Close()
	raw, err := io.ReadAll(io.LimitReader(resp.Body, 1<<20))
	if err != nil {
		return info, err
	}
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		return info, fmt.Errorf("provider returned HTTP %d: %s", resp.StatusCode, strings.TrimSpace(string(raw)))
	}
	if err := json.Unmarshal(raw, &info); err != nil {
		return info, err
	}
	return info, nil
}

type OnlineSlotStatus struct {
	SlotID       string
	PlayerOnline bool
}

// InspectOnlineSlots reads only presence scalars, without touching slot views.
func InspectOnlineSlots(engine *hub.Engine) []OnlineSlotStatus {
	out, _ := store.ReadOnly(engine.Persistence(), func(d *store.HubStoreData) ([]OnlineSlotStatus, *model.G2AError) {
		slots := make([]OnlineSlotStatus, 0, len(d.Slots))
		for _, slot := range d.Slots {
			slots = append(slots, OnlineSlotStatus{SlotID: slot.SlotID, PlayerOnline: slot.PlayerOnline})
		}
		return slots, nil
	})
	// Preserve the existing traversal order without holding the store lock.
	sort.Slice(out, func(i, j int) bool { return out[i].SlotID < out[j].SlotID })
	return out
}

func InspectStandardizedSlots(engine *hub.Engine) []StandardizedSlotSummary {
	out, _ := store.ReadOnly(engine.Persistence(), func(d *store.HubStoreData) ([]StandardizedSlotSummary, *model.G2AError) {
		keys := make([]string, 0, len(d.Slots))
		for k := range d.Slots {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		res := make([]StandardizedSlotSummary, 0, len(keys))
		for _, k := range keys {
			sl := d.Slots[k]
			v := d.SlotViews[k]
			var ep, rev int64
			brief := map[string]any{}
			methods := make([]model.ActiveMethodGrant, 0)
			settled := make([]model.OriginExecuteReply, 0)
			if v != nil {
				ep = v.Epoch
				rev = v.Rev
				if v.StateBrief != nil {
					brief = v.StateBrief
				}
				mkeys := make([]string, 0, len(v.Methods))
				for mk := range v.Methods {
					mkeys = append(mkeys, mk)
				}
				sort.Strings(mkeys)
				for _, mk := range mkeys {
					g := v.Methods[mk]
					if g.Targets == nil {
						g.Targets = []model.TargetCandidate{}
					}
					methods = append(methods, g)
				}
				start := 0
				if len(v.SettledOrder) > 8 {
					start = len(v.SettledOrder) - 8
				}
				for _, eid := range v.SettledOrder[start:] {
					if rep, ok := v.SettledExecutions[eid]; ok {
						settled = append(settled, rep)
					}
				}
			}
			caps := make([]model.CapabilityEntry, len(sl.Capabilities))
			copy(caps, sl.Capabilities)
			res = append(res, StandardizedSlotSummary{
				SlotID:           sl.SlotID,
				RoleKind:         sl.RoleKind,
				BillingMode:      sl.BillingMode,
				PlayerID:         sl.PlayerID,
				GameInstanceID:   sl.GameInstanceID,
				PlayerOnline:     sl.PlayerOnline,
				Epoch:            ep,
				Rev:              rev,
				StateBrief:       brief,
				ActiveMethods:    methods,
				Capabilities:     caps,
				RecentExecutions: settled,
			})
		}
		return res, nil
	})
	return out
}

func PreApproveFullSlotScope(engine *hub.Engine, slotID, coreID string) error {
	_, gErr := store.Atomic(engine.Persistence(), func(d *store.HubStoreData) (bool, *model.G2AError) {
		slot, ok := d.Slots[slotID]
		if !ok {
			return false, model.NewError(model.ErrNotFound, 404, "unknown slot_id: "+slotID)
		}
		permitted := make(map[string][]string)
		for _, capDef := range slot.Capabilities {
			var actors []string
			for _, a := range capDef.PermittedActors {
				if slot.RoleKind == "independent_npc" && a == "player" {
					continue
				}
				actors = append(actors, a)
			}
			if len(actors) > 0 {
				sort.Strings(actors)
				permitted[capDef.MethodID] = actors
			}
		}
		for _, allowAudio := range []bool{false, true} {
			frozen := model.FrozenScope{
				PlayerID:              slot.PlayerID,
				CoreID:                coreID,
				GameInstanceID:        slot.GameInstanceID,
				SlotID:                slot.SlotID,
				RoleKind:              slot.RoleKind,
				BillingMode:           slot.BillingMode,
				PermittedMethods:      permitted,
				CapabilityTableDigest: slot.CapabilityTableDigest,
				AllowVisual:           false,
				AllowAudio:            allowAudio,
				AllowChat:             true,
			}
			digest, err := jcs.DigestSHA256("g2a.scope.v1", frozen)
			if err != nil {
				return false, model.NewError(model.ErrInvalidRequest, 400, err.Error())
			}
			if d.ApprovedScopes == nil {
				d.ApprovedScopes = make(map[string]bool)
			}
			d.ApprovedScopes[digest] = true
		}
		return true, nil
	})
	if gErr != nil {
		return fmt.Errorf("%s", gErr.Message)
	}
	return nil
}

func (m *Manager) runBidirectionalTunnel(t *activeTunnel) {
	ctx, relayToken := t.ctx, t.token
	streamClient := &http.Client{
		Transport: &http.Transport{
			Proxy:                 nil,
			TLSClientConfig:       &tls.Config{MinVersion: tls.VersionTLS13},
			TLSHandshakeTimeout:   4 * time.Second,
			ResponseHeaderTimeout: 4 * time.Second,
		},
		CheckRedirect: transportpolicy.RejectRedirect,
	}
	defer streamClient.CloseIdleConnections()
	sem := make(chan struct{}, 64)
	var subMu sync.Mutex
	subs := make(map[string]context.CancelFunc)
	lastEv := make(map[string]string)

	defer func() {
		subMu.Lock()
		for sid, cancelFn := range subs {
			cancelFn()
			delete(subs, sid)
		}
		subMu.Unlock()
	}()

	postUplink := func(parent context.Context, up relay.UplinkFrame) error {
		ctx, cancel := context.WithTimeout(parent, 10*time.Second)
		defer cancel()
		raw, err := json.Marshal(up)
		if err != nil {
			return err
		}
		upURL := fmt.Sprintf("%s/g2a/v1/relay/up?hub_id=%s", t.baseURL, url.QueryEscape(t.hubID))
		req, err := http.NewRequestWithContext(ctx, http.MethodPost, upURL, bytes.NewReader(raw))
		if err != nil {
			return err
		}
		req.Header.Set("Content-Type", "application/json")
		if strings.TrimSpace(relayToken) != "" {
			req.Header.Set("Authorization", "Bearer "+strings.TrimSpace(relayToken))
		}
		resp, err := m.httpClient.Do(req)
		if err != nil {
			return err
		}
		defer resp.Body.Close()
		if _, err := io.Copy(io.Discard, io.LimitReader(resp.Body, 4096)); err != nil {
			return err
		}
		if resp.StatusCode < 200 || resp.StatusCode >= 300 {
			return fmt.Errorf("uplink HTTP %d", resp.StatusCode)
		}
		return nil
	}

	forwardEvents := func(subCtx context.Context, sessionID string) {
		subMu.Lock()
		cursor := lastEv[sessionID]
		subMu.Unlock()
		ch, unsub := m.engine.PushStream().SubscribeAfter(sessionID, cursor != "", cursor)
		defer func() {
			unsub()
			subMu.Lock()
			delete(subs, sessionID)
			subMu.Unlock()
		}()
		for {
			select {
			case <-subCtx.Done():
				return
			case ev, ok := <-ch:
				if !ok {
					return
				}
				evCopy := ev
				for postUplink(subCtx, relay.UplinkFrame{Kind: "event", Event: &evCopy}) != nil {
					select {
					case <-subCtx.Done():
						return
					case <-time.After(250 * time.Millisecond):
					}
				}
				if ev.EventID != "" {
					subMu.Lock()
					lastEv[sessionID] = ev.EventID
					if ev.Event == "session.closed" {
						delete(lastEv, sessionID)
					}
					subMu.Unlock()
				}
				if ev.Event == "session.closed" {
					return
				}
			}
		}
	}

	handleDownlink := func(rawJSON string) {
		var frame relay.DownlinkRequestFrame
		if err := json.Unmarshal([]byte(rawJSON), &frame); err != nil || frame.TunnelReqID == "" {
			return
		}
		rec := httptest.NewRecorder()
		hReq, err := http.NewRequestWithContext(ctx, http.MethodPost, "/g2a/v1/core", bytes.NewReader(frame.Body))
		if err != nil {
			return
		}
		hReq.Header.Set("Content-Type", "application/json")
		if frame.CoreBearer != "" {
			hReq.Header.Set("Authorization", "Bearer "+frame.CoreBearer)
		}
		m.coreHandler.ServeHTTP(rec, hReq)
		respBytes := rec.Body.Bytes()
		var replyEnv model.ReplyEnvelope
		if err := json.Unmarshal(respBytes, &replyEnv); err == nil &&
			rec.Code >= 200 && rec.Code < 300 &&
			replyEnv.Acceptance == model.AcceptanceAccepted &&
			replyEnv.Error == nil && replyEnv.SessionID != nil {
			sid := *replyEnv.SessionID
			if sid != "" {
				subMu.Lock()
				if _, exists := subs[sid]; !exists {
					sCtx, sCancel := context.WithCancel(ctx)
					subs[sid] = sCancel
					go forwardEvents(sCtx, sid)
				}
				subMu.Unlock()
			}
		}
		_ = postUplink(ctx, relay.UplinkFrame{
			Kind:        "reply",
			TunnelReqID: frame.TunnelReqID,
			HTTPStatus:  rec.Code,
			RetryAfter:  rec.Header().Get("Retry-After"),
			Reply:       json.RawMessage(respBytes),
		})
		var request struct {
			Operation string `json:"operation"`
		}
		if json.Unmarshal(frame.Body, &request) == nil {
			switch request.Operation {
			case "queue.submit", "chat.send":
				m.activityWake.Notify()
			}
		}
	}

	downURL := fmt.Sprintf("%s/g2a/v1/relay/down?hub_id=%s", t.baseURL, url.QueryEscape(t.hubID))
	for {
		if ctx.Err() != nil {
			return
		}
		req, err := http.NewRequestWithContext(ctx, http.MethodGet, downURL, nil)
		if err != nil {
			return
		}
		req.Header.Set("Accept", "text/event-stream")
		if strings.TrimSpace(relayToken) != "" {
			req.Header.Set("Authorization", "Bearer "+strings.TrimSpace(relayToken))
		}
		resp, err := streamClient.Do(req)
		if err != nil {
			select {
			case <-ctx.Done():
				return
			case <-time.After(250 * time.Millisecond):
				continue
			}
		}
		if resp.StatusCode == http.StatusOK && isRelayEventStream(resp.Header.Get("Content-Type")) {
			m.setStreaming(t, true)
			_ = scanDownlink(resp.Body, func(frame string) bool {
				select {
				case sem <- struct{}{}:
				case <-ctx.Done():
					return false
				}
				go func() {
					defer func() { <-sem }()
					handleDownlink(frame)
				}()
				return true
			})
			m.setStreaming(t, false)
		} else if (resp.StatusCode == http.StatusUnauthorized || resp.StatusCode == http.StatusForbidden) && m.rejectUnbound(t) {
			_ = resp.Body.Close()
			return
		}
		// A rejected streaming response may never end; close it without blocking on drain.
		_ = resp.Body.Close()
		select {
		case <-ctx.Done():
			return
		case <-time.After(400 * time.Millisecond):
		}
	}
}

func isRelayEventStream(contentType string) bool {
	mediaType, _, _ := strings.Cut(contentType, ";")
	return strings.EqualFold(strings.TrimSpace(mediaType), "text/event-stream")
}

func scanDownlink(body io.Reader, dispatch func(string) bool) error {
	const maxRelayFrameBytes = 8 << 20 // A core JSON request is nested in an SSE envelope.
	scanner := bufio.NewScanner(body)
	scanner.Buffer(make([]byte, 4096), maxRelayFrameBytes)
	var frame strings.Builder
	for scanner.Scan() {
		line := scanner.Text()
		if line == "" {
			if frame.Len() > 0 {
				if !dispatch(strings.TrimSuffix(frame.String(), "\n")) {
					return nil
				}
				frame.Reset()
			}
			continue
		}
		if data, ok := strings.CutPrefix(line, "data:"); ok {
			data = strings.TrimPrefix(data, " ")
			if len(data) >= maxRelayFrameBytes-frame.Len() {
				return fmt.Errorf("provider SSE frame exceeds size limit")
			}
			frame.WriteString(data)
			frame.WriteByte('\n')
		}
	}
	return scanner.Err()
}

func (m *Manager) AttachSlot(req AttachRequest) (*SlotBinding, error) {
	if strings.TrimSpace(req.SlotID) == "" {
		return nil, fmt.Errorf("slot_id is required")
	}
	relayToken := req.RelayToken
	if relayToken == "" {
		relayToken = req.ProviderAPIKey
	}
	cleanURL, err := validateProviderURL(req.ProviderURL, req.ProviderAPIKey, req.AllowInsecureHTTP)
	if err != nil {
		return nil, err
	}
	hubID := strings.TrimSpace(req.HubID)
	if hubID == "" {
		hubID = "hub-local"
	}
	coreID := strings.TrimSpace(req.CoreID)
	if coreID == "" {
		coreID = "mot-rust-provider"
	}
	coreToken := req.CoreToken
	if coreToken == "" {
		coreToken = coreID
	}
	tenantID := strings.TrimSpace(req.TenantID)
	if tenantID == "" {
		tenantID = "default"
	}

	providerID := req.ProviderID
	if providerID == "" {
		providerID = coreID
	}
	unlock := m.lockSlot(req.SlotID)
	defer unlock()
	m.mu.Lock()
	closed := m.closed
	m.mu.Unlock()
	if closed {
		return nil, fmt.Errorf("provider bridge closed")
	}
	if b, exists := m.GetBinding(req.SlotID); exists {
		if b.UserID != req.UserID || b.TenantID != tenantID {
			return nil, ErrSlotOwner
		}
		same := (req.UserID == "" || b.ProactiveEnabled == req.AllowProactive) &&
			b.ProviderID == providerID && b.ProviderURL == cleanURL &&
			b.ProviderAPIKey == req.ProviderAPIKey && b.RelayToken == relayToken &&
			b.AllowInsecureHTTP == req.AllowInsecureHTTP && b.HubID == hubID &&
			b.CoreID == coreID && b.CoreToken == coreToken && b.requestedPlanner == req.PlannerMode
		if (req.OnlyIfMissing || same) && m.HasLiveBinding(req.SlotID) {
			return b, nil
		}
		if err := m.detachLocked(req.SlotID, req.UserID); err != nil {
			return nil, err
		}
	}

	if err := PreApproveFullSlotScope(m.engine, req.SlotID, coreID); err != nil {
		return nil, err
	}

	tunnel, err := m.ensureTunnel(cleanURL, relayToken, hubID, req.AllowInsecureHTTP)
	if err != nil {
		return nil, err
	}
	defer m.releaseOpening(tunnel)

	payload := map[string]any{
		"slot_id":      req.SlotID,
		"tenant_id":    tenantID,
		"hub_id":       hubID,
		"core_token":   coreToken,
		"auto_submit":  true,
		"planner_mode": req.PlannerMode,
		"requested_scope": map[string]any{
			"allow_chat":   true,
			"allow_visual": false,
			"allow_audio":  true,
		},
	}
	if req.PlannerMode == "" {
		delete(payload, "planner_mode")
	}
	if req.UserID != "" {
		payload["allow_proactive"] = req.AllowProactive
	}
	bodyBytes, _ := json.Marshal(payload)
	hReq, err := http.NewRequest(http.MethodPost, cleanURL+"/mot/v1/sessions", bytes.NewReader(bodyBytes))
	if err != nil {
		return nil, err
	}
	hReq.Header.Set("Content-Type", "application/json")
	if strings.TrimSpace(req.ProviderAPIKey) != "" {
		hReq.Header.Set("Authorization", "Bearer "+strings.TrimSpace(req.ProviderAPIKey))
	}
	resp, err := m.httpClient.Do(hReq)
	if err != nil {
		return nil, err
	}
	defer resp.Body.Close()
	raw, readErr := io.ReadAll(io.LimitReader(resp.Body, (1<<20)+1))
	var parsed struct {
		OK      bool   `json:"ok"`
		Error   string `json:"error"`
		Session struct {
			ProviderSessionID string `json:"provider_session_id"`
			G2ASessionID      string `json:"g2a_session_id"`
			PlannerMode       string `json:"planner_mode"`
			State             string `json:"state"`
			ProactiveEnabled  *bool  `json:"proactive_enabled"`
			TenantID          string `json:"tenant_id"`
			SlotID            string `json:"slot_id"`
		} `json:"session"`
	}
	if readErr != nil || len(raw) > 1<<20 || json.Unmarshal(raw, &parsed) != nil {
		return nil, fmt.Errorf("invalid provider open_session response")
	}
	if resp.StatusCode < 200 || resp.StatusCode >= 300 || !parsed.OK {
		errMsg := parsed.Error
		if errMsg == "" {
			errMsg = strings.TrimSpace(string(raw))
		}
		return nil, fmt.Errorf("provider open_session failed: %s", errMsg)
	}

	if parsed.Session.ProviderSessionID == "" || parsed.Session.G2ASessionID == "" ||
		parsed.Session.TenantID != tenantID || parsed.Session.SlotID != req.SlotID {
		return nil, fmt.Errorf("provider open_session identity mismatch")
	}
	binding := &SlotBinding{
		SlotID:            req.SlotID,
		TenantID:          tenantID,
		UserID:            req.UserID,
		ProviderID:        providerID,
		ProviderURL:       cleanURL,
		ProviderAPIKey:    req.ProviderAPIKey,
		RelayToken:        relayToken,
		AllowInsecureHTTP: req.AllowInsecureHTTP,
		HubID:             hubID,
		CoreID:            coreID,
		CoreToken:         coreToken,
		ProviderSessionID: parsed.Session.ProviderSessionID,
		G2ASessionID:      parsed.Session.G2ASessionID,
		PlannerMode:       parsed.Session.PlannerMode,
		requestedPlanner:  req.PlannerMode,
		ProactiveEnabled:  parsed.Session.ProactiveEnabled != nil && *parsed.Session.ProactiveEnabled,
		State:             parsed.Session.State,
		// Opening a session is not an acknowledgement of its first activity.
		// A game event can arrive before the open response is serialized.
		CreatedMs: time.Now().UnixMilli(),
	}
	if req.UserID != "" && (parsed.Session.ProactiveEnabled == nil || binding.ProactiveEnabled != req.AllowProactive) {
		if err := m.deleteProviderSession(binding); err != nil {
			return nil, fmt.Errorf("unconfirmed proactive policy, close failed: %w", err)
		}
		return nil, fmt.Errorf("provider did not confirm the requested proactive policy")
	}

	m.mu.Lock()
	if m.closed {
		m.mu.Unlock()
		if err := m.deleteProviderSession(binding); err != nil {
			return nil, err
		}
		return nil, fmt.Errorf("provider bridge closed during attach")
	}
	m.bindings[req.SlotID] = binding
	cp := *binding
	m.mu.Unlock()
	return &cp, nil
}

func (m *Manager) ListBindings() []SlotBinding {
	m.mu.Lock()
	defer m.mu.Unlock()
	keys := make([]string, 0, len(m.bindings))
	for k := range m.bindings {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	out := make([]SlotBinding, 0, len(keys))
	for _, k := range keys {
		out = append(out, *m.bindings[k])
	}
	return out
}

func (m *Manager) GetBinding(slotID string) (*SlotBinding, bool) {
	m.mu.Lock()
	defer m.mu.Unlock()
	b, ok := m.bindings[slotID]
	if !ok {
		return nil, false
	}
	cp := *b
	return &cp, true
}

func (m *Manager) HasLiveBinding(slotID string) bool {
	b, ok := m.GetBinding(slotID)
	if !ok || b == nil {
		return false
	}
	alive, _ := store.ReadOnly(m.engine.Persistence(), func(d *store.HubStoreData) (bool, *model.G2AError) {
		sess, exists := d.Sessions[b.G2ASessionID]
		if !exists || sess == nil || sess.State == "closed" {
			return false, nil
		}
		if slot, sok := d.Slots[slotID]; sok && slot != nil {
			if slot.CapabilityTableDigest != "" && sess.Scope.CapabilityTableDigest != slot.CapabilityTableDigest {
				return false, nil
			}
		}
		return true, nil
	})
	return alive
}

func (m *Manager) deleteProviderSession(b *SlotBinding) error {
	req, err := http.NewRequest(http.MethodDelete, fmt.Sprintf("%s/mot/v1/sessions/%s", b.ProviderURL, url.PathEscape(b.ProviderSessionID)), nil)
	if err != nil {
		return err
	}
	if strings.TrimSpace(b.ProviderAPIKey) != "" {
		req.Header.Set("Authorization", "Bearer "+strings.TrimSpace(b.ProviderAPIKey))
	}
	resp, err := m.httpClient.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	_, _ = io.Copy(io.Discard, io.LimitReader(resp.Body, 4096))
	if resp.StatusCode != http.StatusNotFound && (resp.StatusCode < 200 || resp.StatusCode >= 300) {
		return fmt.Errorf("delete provider session HTTP %d", resp.StatusCode)
	}
	return nil
}

func (m *Manager) InvokeSlot(slotID, command, trigger string) (InvokeResult, error) {
	b, ok := m.GetBinding(slotID)
	if !ok {
		return InvokeResult{}, fmt.Errorf("slot %s is not attached to any companion provider", slotID)
	}
	return m.InvokeBoundSlot(*b, command, trigger)
}

func (m *Manager) SetBoundState(expected SlotBinding, state string) error {
	slotID := expected.SlotID
	unlock := m.lockSlot(slotID)
	defer unlock()
	cp, ok := m.GetBinding(slotID)
	if !ok || !cp.sameSession(expected) {
		return fmt.Errorf("slot binding changed")
	}
	if state == "active" && cp.MeteringError != "" {
		return ErrMeteringPending
	}
	rawBody, _ := json.Marshal(map[string]string{"state": state})
	u := fmt.Sprintf("%s/mot/v1/sessions/%s/state", cp.ProviderURL, url.PathEscape(cp.ProviderSessionID))
	req, err := http.NewRequest(http.MethodPost, u, bytes.NewReader(rawBody))
	if err != nil {
		return err
	}
	req.Header.Set("Content-Type", "application/json")
	if strings.TrimSpace(cp.ProviderAPIKey) != "" {
		req.Header.Set("Authorization", "Bearer "+strings.TrimSpace(cp.ProviderAPIKey))
	}
	resp, err := m.httpClient.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		return fmt.Errorf("set state HTTP %d", resp.StatusCode)
	}
	var response struct {
		OK      bool        `json:"ok"`
		Session SlotBinding `json:"session"`
	}
	raw, err := io.ReadAll(io.LimitReader(resp.Body, (1<<20)+1))
	if err != nil || len(raw) > 1<<20 || json.Unmarshal(raw, &response) != nil || !response.OK ||
		response.Session.ProviderSessionID != cp.ProviderSessionID || response.Session.G2ASessionID != cp.G2ASessionID ||
		response.Session.State != state || response.Session.TenantID != cp.TenantID || response.Session.SlotID != slotID {
		return fmt.Errorf("unverified provider state response")
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	live := m.bindings[slotID]
	if live == nil || !live.sameSession(expected) {
		return fmt.Errorf("slot binding changed")
	}
	live.State = state
	return nil
}

func (m *Manager) ReadNewActivities(slotID string) ([]ActivityRecord, *SlotBinding, error) {
	m.mu.Lock()
	b, ok := m.bindings[slotID]
	if !ok {
		m.mu.Unlock()
		return nil, nil, nil
	}
	cp := *b
	m.mu.Unlock()

	actURL := fmt.Sprintf("%s/mot/v1/sessions/%s/activity?since_seq=%d", cp.ProviderURL, url.PathEscape(cp.ProviderSessionID), cp.LastMeteredSeq)
	req, err := http.NewRequest(http.MethodGet, actURL, nil)
	if err != nil {
		return nil, &cp, err
	}
	if strings.TrimSpace(cp.ProviderAPIKey) != "" {
		req.Header.Set("Authorization", "Bearer "+strings.TrimSpace(cp.ProviderAPIKey))
	}
	resp, err := m.httpClient.Do(req)
	if err != nil {
		return nil, &cp, err
	}
	defer resp.Body.Close()
	if resp.StatusCode == http.StatusNotFound {
		m.mu.Lock()
		if live := m.bindings[slotID]; live == b && live.MeteringError == "" {
			delete(m.bindings, slotID)
		}
		m.mu.Unlock()
		return nil, nil, nil
	}
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		return nil, &cp, fmt.Errorf("activity HTTP %d", resp.StatusCode)
	}
	const maxActivityBody = 1 << 20
	raw, err := io.ReadAll(io.LimitReader(resp.Body, maxActivityBody+1))
	if err != nil {
		return nil, &cp, fmt.Errorf("read activity body: %w", err)
	}
	if len(raw) > maxActivityBody {
		return m.acceptActivities(b, cp, nil)
	}
	return m.acceptActivities(b, cp, raw)
}
