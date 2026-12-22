package platform

import (
	"encoding/json"
	"io"
	"net/http"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/providerbridge"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func (g *Gateway) gameSummary(w http.ResponseWriter, r *http.Request) {
	user, ok := g.requireUser(w, r)
	if !ok {
		return
	}
	bindings := make([]providerbridge.SlotBinding, 0)
	owners := make(map[string]string)
	sessions := make(map[string]string)
	for _, b := range g.bridge.ListBindings() {
		owners[b.SlotID] = b.UserID
		if b.UserID == user.UserID && b.G2ASessionID != "" {
			bindings = append(bindings, b)
			sessions[b.G2ASessionID] = b.SlotID
		}
	}
	slots := make([]providerbridge.StandardizedSlotSummary, 0)
	for _, sl := range providerbridge.InspectStandardizedSlots(g.engine) {
		if owner, bound := owners[sl.SlotID]; !bound {
			// Slot discovery is needed for the bind picker. It is not a
			// license to read player identities, commands or game state.
			slots = append(slots, providerbridge.StandardizedSlotSummary{
				SlotID: sl.SlotID, PlayerOnline: sl.PlayerOnline, Capabilities: []model.CapabilityEntry{},
			})
		} else if owner == user.UserID {
			slots = append(slots, sl)
		}
	}
	dash := g.engine.SnapshotDashboardStatus()
	pending := dash["pending"].(map[string]any)
	queues := make([]hub.PendingQueuePrompt, 0)
	for _, q := range pending["queue_prompts"].([]hub.PendingQueuePrompt) {
		if _, owned := sessions[q.SessionID]; owned && !q.RequireNativeRealMoneyUI {
			queues = append(queues, q)
		}
	}
	audit := make([]store.AuditEntry, 0)
	for _, e := range dash["audit_log"].([]store.AuditEntry) {
		if slot, owned := sessions[e.SessionID]; owned && (e.SlotID == "" || e.SlotID == slot) {
			audit = append(audit, e)
		}
	}
	writeJSON(w, http.StatusOK, map[string]any{
		"ok": true, "user": user, "origin_addr": g.originAddr, "core_addr": g.coreAddr,
		"slots": slots, "bindings": bindings, "audit_log": audit,
		"pending": map[string]any{"queue_prompts": queues, "scope_prompts": []hub.PendingScopePrompt{}, "resume_prompts": []hub.PendingResumePrompt{}},
	})
}

func (g *Gateway) decideQueue(w http.ResponseWriter, r *http.Request) {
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
		Approved    *bool  `json:"approved"`
	}
	decoder := json.NewDecoder(http.MaxBytesReader(w, r.Body, 16<<10))
	decoder.DisallowUnknownFields()
	if decoder.Decode(&body) != nil || decoder.Decode(new(any)) != io.EOF || body.Approved == nil ||
		body.SessionID == "" || body.QueueID == "" || body.QueueDigest == "" || body.Fingerprint == "" {
		writeErr(w, http.StatusBadRequest, "invalid confirmation")
		return
	}
	user, ok := g.requireUser(w, r)
	if !ok {
		return
	}
	for _, b := range g.bridge.ListBindings() {
		if b.UserID != user.UserID || b.G2ASessionID != body.SessionID {
			continue
		}
		if *body.Approved && (b.MeteringError != "" || b.State != "active") {
			writeErr(w, http.StatusConflict, "会话已暂停或正在对账")
			return
		}
		if err := g.engine.OnSlotConfirmationResult(b.SlotID, body.SessionID, body.QueueID, body.QueueDigest, body.Fingerprint, *body.Approved); err != nil {
			writeErr(w, err.HTTPStatus, err.Message)
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{"ok": true})
		return
	}
	writeErr(w, http.StatusForbidden, "无权决定该会话的队列")
}
