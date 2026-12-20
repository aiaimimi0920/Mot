package providerbridge

import (
	"bytes"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strings"
)

var (
	ErrUnknownCommand     = errors.New("command_unknown")
	ErrCommandPending     = errors.New("command_pending")
	ErrCommandConflict    = errors.New("command_conflict")
	ErrReceiptUnavailable = errors.New("command_receipt_unavailable")
	ErrCommandCapacity    = errors.New("command_capacity")
)

func (m *Manager) InvokeBoundSlot(expected SlotBinding, command, trigger string) (InvokeResult, error) {
	return m.postInvocation(expected, command, trigger, "", false)
}

// Paid commands use separate routes: never fall back to a legacy Provider
// that would silently ignore a request ID or execute a receipt lookup.
func (m *Manager) PaidCommand(expected SlotBinding, id, command string, lookup bool) (InvokeResult, error) {
	if id == "" || expected.UserID == "" {
		return InvokeResult{}, fmt.Errorf("missing paid command identity")
	}
	return m.postInvocation(expected, command, "", id, lookup)
}

func (m *Manager) postInvocation(expected SlotBinding, command, trigger, id string, lookup bool) (InvokeResult, error) {
	var zero InvokeResult
	cp, ok := m.GetBinding(expected.SlotID)
	if !ok || !cp.sameSession(expected) {
		return zero, fmt.Errorf("slot binding changed")
	}
	if cp.MeteringError != "" {
		return zero, ErrMeteringPending
	}

	route := "invoke"
	digest := ""
	payload := map[string]string{}
	if id != "" {
		digest = fmt.Sprintf("sha256:%x", sha256.Sum256([]byte("mot.command.v1\x00"+command)))
		payload["request_id"] = id
		if lookup {
			route = "command-receipt"
			payload["command_digest"] = digest
		} else {
			route = "commands"
			payload["command"] = command
		}
	} else {
		if cp.UserID != "" {
			return zero, fmt.Errorf("paid commands require a request ID")
		}
		if strings.TrimSpace(command) != "" {
			payload["command"] = strings.TrimSpace(command)
		}
		if strings.TrimSpace(trigger) != "" {
			payload["trigger"] = strings.TrimSpace(trigger)
		}
	}
	bodyBytes, _ := json.Marshal(payload)
	invokeURL := fmt.Sprintf("%s/mot/v1/sessions/%s/%s", cp.ProviderURL, url.PathEscape(cp.ProviderSessionID), route)
	req, err := http.NewRequest(http.MethodPost, invokeURL, bytes.NewReader(bodyBytes))
	if err != nil {
		return zero, err
	}
	req.Header.Set("Content-Type", "application/json")
	if strings.TrimSpace(cp.ProviderAPIKey) != "" {
		req.Header.Set("Authorization", "Bearer "+strings.TrimSpace(cp.ProviderAPIKey))
	}
	resp, err := m.httpClient.Do(req)
	if err != nil {
		return zero, err
	}
	defer resp.Body.Close()
	const maxInvokeBody = 2 << 20
	raw, err := io.ReadAll(io.LimitReader(resp.Body, maxInvokeBody+1))
	var parsed struct {
		OK        bool   `json:"ok"`
		Error     string `json:"error"`
		RequestID string `json:"request_id"`
		Digest    string `json:"command_digest"`
		Replayed  *bool  `json:"replayed"`
		Result    struct {
			InvokeResult
			Counters wireUsage `json:"usage"`
		} `json:"result"`
	}
	if err != nil || len(raw) > maxInvokeBody || json.Unmarshal(raw, &parsed) != nil {
		return zero, fmt.Errorf("invalid provider invoke response")
	}
	if id != "" && !parsed.OK {
		if lookup && resp.StatusCode == http.StatusNotFound && parsed.Error == ErrUnknownCommand.Error() {
			return zero, ErrUnknownCommand
		}
		if resp.StatusCode == http.StatusConflict {
			for _, code := range []error{ErrCommandPending, ErrCommandConflict, ErrReceiptUnavailable, ErrCommandCapacity} {
				if parsed.Error == code.Error() {
					return zero, code
				}
			}
		}
	}
	if resp.StatusCode < 200 || resp.StatusCode >= 300 || !parsed.OK {
		return zero, fmt.Errorf("provider invoke failed: HTTP %d: %s", resp.StatusCode, parsed.Error)
	}
	if parsed.Result.ProviderSessionID != cp.ProviderSessionID || parsed.Result.G2ASessionID != cp.G2ASessionID {
		return zero, fmt.Errorf("provider invoke session mismatch")
	}

	// The receipt is not a billing acknowledgement. Keep the ordered cursor so
	// the meter can retry this activity and any still-unsettled earlier ones.
	usage, valid := parsed.Result.Counters.checked()
	if !valid && cp.UserID != "" {
		return zero, fmt.Errorf("invalid provider invoke usage")
	}
	if id != "" {
		if parsed.RequestID != id || parsed.Digest != digest || parsed.Replayed == nil || (lookup && !*parsed.Replayed) ||
			parsed.Result.Trigger != "player_command" || parsed.Result.GoalID == "" ||
			(parsed.Result.ActivitySeq == 0 && !usage.UnusedCancellation(parsed.Result.GoalStatus)) {
			return zero, fmt.Errorf("invalid paid command receipt")
		}
		parsed.Result.Replayed = *parsed.Replayed
	}
	parsed.Result.Usage = usage
	return parsed.Result.InvokeResult, nil
}
