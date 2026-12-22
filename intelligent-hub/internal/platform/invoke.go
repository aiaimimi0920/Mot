package platform

import (
	"encoding/hex"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"strings"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/providerbridge"
)

type commandRequest struct {
	SlotID    string `json:"slot_id"`
	SessionID string `json:"provider_session_id"`
	RequestID string `json:"request_id"`
	Command   string `json:"command"`
	Lookup    bool   `json:"receipt_only"`
}

func (g *Gateway) invokeCommand(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		writeErr(w, http.StatusMethodNotAllowed, "POST required")
		return
	}
	if _, ok := g.requireUser(w, r); !ok {
		return
	}
	var req commandRequest
	d := json.NewDecoder(http.MaxBytesReader(w, r.Body, 64<<10))
	d.DisallowUnknownFields()
	if d.Decode(&req) != nil || d.Decode(new(any)) != io.EOF {
		writeErr(w, http.StatusBadRequest, "invalid command request")
		return
	}
	user, ok := g.requireUser(w, r)
	if !ok {
		return
	}
	req.Command = strings.TrimSpace(req.Command)
	_, err := hex.DecodeString(req.RequestID)
	if err != nil || len(req.RequestID) != 32 || strings.ToLower(req.RequestID) != req.RequestID ||
		req.SlotID == "" || req.SessionID == "" || req.Command == "" || len(req.Command) > 8192 {
		writeErr(w, http.StatusBadRequest, "invalid slot_id, provider_session_id, request_id or command")
		return
	}
	b, exists := g.bridge.GetBinding(req.SlotID)
	if !exists || b.UserID != user.UserID {
		writeErr(w, http.StatusForbidden, "该槽位不属于当前账户")
		return
	}
	if req.SessionID != b.ProviderSessionID {
		writeErr(w, http.StatusConflict, "会话已更换，旧指令不能转交新会话")
		return
	}
	if b.MeteringError != "" {
		writeErr(w, http.StatusConflict, "该会话正在核对计费记录，请勿重复提交")
		return
	}
	_, _, balanceErr := g.store.CheckBalanceForProvider(user.UserID, b.ProviderID)
	// A paid command may have consumed the last credits before the HTTP reply
	// was lost. A digest-only read must neither resume the session nor debit it.
	if req.Lookup || balanceErr != nil || b.State == "suspended" {
		res, err := g.bridge.PaidCommand(*b, req.RequestID, req.Command, true)
		if err == nil {
			g.respondCommand(w, *b, req.RequestID, res, true)
			return
		}
		if !errors.Is(err, providerbridge.ErrUnknownCommand) || req.Lookup {
			commandFailure(w, err)
			return
		}
		if balanceErr != nil {
			status := http.StatusBadRequest
			if strings.HasPrefix(balanceErr.Error(), "insufficient_credits") {
				status = http.StatusPaymentRequired
			}
			writeErr(w, status, balanceErr.Error())
			return
		}
		if err := g.bridge.SetBoundState(*b, "active"); err != nil {
			writeErr(w, http.StatusBadGateway, "无法确认会话已恢复")
			return
		}
		b.State = "active"
	}
	res, err := g.bridge.PaidCommand(*b, req.RequestID, req.Command, false)
	if err != nil {
		commandFailure(w, err)
		return
	}
	g.respondCommand(w, *b, req.RequestID, res, false)
}

func commandFailure(w http.ResponseWriter, err error) {
	switch err {
	case providerbridge.ErrCommandPending, providerbridge.ErrCommandConflict,
		providerbridge.ErrReceiptUnavailable, providerbridge.ErrCommandCapacity, providerbridge.ErrMeteringPending:
		writeErr(w, http.StatusConflict, err.Error())
	case providerbridge.ErrUnknownCommand:
		writeErr(w, http.StatusNotFound, err.Error())
	default:
		writeErr(w, http.StatusBadGateway, "未能核实执行回执，请用原请求标识查询，不要重复下达指令")
	}
}

func (g *Gateway) respondCommand(w http.ResponseWriter, b providerbridge.SlotBinding, id string, res providerbridge.InvokeResult, lookup bool) {
	response := map[string]any{
		"ok": true, "request_id": id, "replayed": res.Replayed, "result": res, "billing": nil,
	}
	if res.Usage.UnusedCancellation(res.GoalStatus) {
		response["user"], _ = g.store.GetUser(b.UserID)
	} else if lookup {
		current, entry, found := g.store.lookupUsage(b, res.ActivitySeq)
		response["user"] = current
		if found {
			response["billing"] = entry
		} else {
			response["billing_pending"] = true
			response["billing_error"] = "尚未查到入账记录，请稍后核对账单"
		}
	} else {
		entry, current, exhausted, err := g.store.charge(b.UserID, b.ProviderID, b.SlotID,
			res.ProviderSessionID, res.ActivitySeq, res.Usage, res.IntentSummary, true)
		if err != nil {
			g.bridge.MarkChargePending(b, res.ActivitySeq)
			g.suspendBinding(b)
			response["billing_pending"] = true
			response["billing_error"] = "计费尚未确认，请勿重复提交同一指令"
		} else {
			response["billing"], response["user"] = entry, current
			response["suspension_pending"] = exhausted && !g.suspendBinding(b)
		}
	}
	writeJSON(w, http.StatusOK, response)
}
