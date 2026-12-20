package providerbridge

import (
	"encoding/json"
	"fmt"
	"sort"
)

// Missing counters must not be interpreted as an explicitly free cancellation.
type wireUsage struct {
	Prompt     *int64 `json:"prompt_tokens"`
	Completion *int64 `json:"completion_tokens"`
	Total      *int64 `json:"total_tokens"`
	Calls      *int64 `json:"billable_calls"`
	Model      string `json:"model"`
	Planner    string `json:"planner"`
}

func (u wireUsage) checked() (UsageMetrics, bool) {
	if u.Prompt == nil || u.Completion == nil || u.Total == nil || u.Calls == nil ||
		*u.Prompt < 0 || *u.Completion < 0 || *u.Total < 0 || *u.Calls < 0 ||
		*u.Prompt > *u.Total || *u.Completion > *u.Total {
		return UsageMetrics{}, false
	}
	return UsageMetrics{PromptTokens: *u.Prompt, CompletionTokens: *u.Completion,
		TotalTokens: *u.Total, BillableCalls: *u.Calls, Model: u.Model, Planner: u.Planner}, true
}

func (u UsageMetrics) UnusedCancellation(status string) bool {
	return status == "superseded" && u.BillableCalls == 0 && u.TotalTokens == 0 &&
		u.PromptTokens == 0 && u.CompletionTokens == 0
}

type wireActivity struct {
	ActivityRecord
	Counters wireUsage `json:"usage"`
}

func (b *SlotBinding) sameSession(other SlotBinding) bool {
	return b.SlotID == other.SlotID && b.UserID == other.UserID &&
		b.ProviderID == other.ProviderID && b.TenantID == other.TenantID &&
		b.ProviderSessionID == other.ProviderSessionID && b.G2ASessionID == other.G2ASessionID
}

// The Provider returns a bounded tail, not a paginated range. Validate the
// entire unacknowledged interval before exposing even its first debit.
func (m *Manager) acceptActivities(source *SlotBinding, requested SlotBinding, raw []byte) ([]ActivityRecord, *SlotBinding, error) {
	var envelope struct {
		OK     bool `json:"ok"`
		Result struct {
			ProviderSessionID string         `json:"provider_session_id"`
			TenantID          string         `json:"tenant_id"`
			LatestSeq         *uint64        `json:"latest_seq"`
			Activities        []wireActivity `json:"activities"`
		} `json:"result"`
	}
	parseErr := json.Unmarshal(raw, &envelope)
	result := envelope.Result
	acts := result.Activities
	sort.Slice(acts, func(i, j int) bool { return acts[i].Seq < acts[j].Seq })

	m.mu.Lock()
	defer m.mu.Unlock()
	b := m.bindings[requested.SlotID]
	if b != source {
		return nil, nil, nil
	}
	snapshot := func() *SlotBinding { cp := *b; return &cp }
	fail := func(reason string) ([]ActivityRecord, *SlotBinding, error) {
		b.MeteringError = reason
		b.validatedThrough = b.LastMeteredSeq
		return nil, snapshot(), fmt.Errorf("%w: %s", ErrMeteringPending, reason)
	}
	if parseErr != nil || !envelope.OK || result.LatestSeq == nil || acts == nil {
		return fail("invalid_activity_payload")
	}
	if result.ProviderSessionID != b.ProviderSessionID || result.TenantID != b.TenantID {
		return fail("activity_identity_mismatch")
	}
	latest := *result.LatestSeq
	if latest < b.LastMeteredSeq && requested.LastMeteredSeq < b.LastMeteredSeq {
		return nil, snapshot(), nil // a later poll already committed this reply
	}
	if latest < b.LastMeteredSeq || latest < b.reconcileThrough {
		return fail("activity_watermark_regressed")
	}
	b.reconcileThrough = latest
	if len(acts) > 0 && acts[0].Seq == 0 {
		return fail("invalid_activity_sequence")
	}
	first := sort.Search(len(acts), func(i int) bool { return acts[i].Seq > b.LastMeteredSeq })
	acts = acts[first:]
	expected := b.LastMeteredSeq
	verified := make([]ActivityRecord, 0, len(acts))
	for _, act := range acts {
		if act.Seq <= expected || act.Seq-expected != 1 || act.Seq > latest {
			return fail("activity_sequence_gap")
		}
		usage, ok := act.Counters.checked()
		if !ok && b.UserID != "" {
			return fail("invalid_activity_usage")
		}
		act.Usage = usage
		verified = append(verified, act.ActivityRecord)
		expected = act.Seq
	}
	if expected != latest {
		return fail("activity_sequence_gap")
	}
	b.validatedThrough = latest
	if latest == b.LastMeteredSeq {
		b.MeteringError = ""
	}
	return verified, snapshot(), nil
}

// A write error is not an acknowledgement. A concurrent successful debit
// may already have advanced the cursor by the time the error arrives.
func (m *Manager) MarkChargePending(expected SlotBinding, seq uint64) {
	m.mu.Lock()
	defer m.mu.Unlock()
	b := m.bindings[expected.SlotID]
	if b != nil && b.sameSession(expected) && seq > b.LastMeteredSeq {
		b.reconcileThrough = max(b.reconcileThrough, seq)
		b.MeteringError = "activity_charge_pending"
	}
}

func (m *Manager) AcknowledgeActivity(slotID, providerSessionID string, seq uint64) {
	m.mu.Lock()
	defer m.mu.Unlock()
	b := m.bindings[slotID]
	if b == nil || b.ProviderSessionID != providerSessionID || seq <= b.LastMeteredSeq ||
		seq-b.LastMeteredSeq != 1 || seq > b.validatedThrough {
		return
	}
	b.LastMeteredSeq = seq
	if seq == b.reconcileThrough {
		b.MeteringError = ""
	}
}

// DrainNewActivities is the display-only cursor used by mot-hub-cli.
func (m *Manager) DrainNewActivities(slotID string) ([]ActivityRecord, *SlotBinding, error) {
	acts, binding, err := m.ReadNewActivities(slotID)
	if err == nil && binding != nil {
		for _, act := range acts {
			m.AcknowledgeActivity(slotID, binding.ProviderSessionID, act.Seq)
		}
		binding, _ = m.GetBinding(slotID)
	}
	return acts, binding, err
}
