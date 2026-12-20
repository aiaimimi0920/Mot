package providerbridge

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"net/netip"
	"strings"
	"time"
)

const desktopPage = 64

// This is the complete debit identity, not a command receipt. There is no
// field that can replay a command or convey credentials or dialogue.
type DesktopCharge struct {
	UserID      string `json:"user_id"`
	ProviderID  string `json:"provider_id"`
	SlotID      string `json:"slot_id"`
	SessionID   string `json:"session_id"`
	Seq         uint64 `json:"activity_seq"`
	Prompt      int64  `json:"prompt_tokens"`
	Completion  int64  `json:"completion_tokens"`
	Total       int64  `json:"total_tokens"`
	Calls       int64  `json:"billable_calls"`
	Base        int64  `json:"base"`
	PerThousand int64  `json:"per_thousand"`
}

func (c *DesktopCharge) UnmarshalJSON(raw []byte) error {
	// Missing or null counters/rates are not zero-cost values.
	type wire DesktopCharge
	v := wire{Prompt: -1, Completion: -1, Total: -1, Calls: -1, Base: -1, PerThousand: -1}
	d := json.NewDecoder(bytes.NewReader(raw))
	d.DisallowUnknownFields()
	if d.Decode(&v) != nil || v.UserID == "" || v.ProviderID == "" || strings.TrimSpace(v.SlotID) == "" ||
		!strings.HasPrefix(v.SessionID, "psess-") || len(v.SessionID) <= 6 || v.Seq == 0 ||
		v.Prompt < 0 || v.Completion < 0 || v.Total < 0 || v.Calls < 0 || v.Prompt > v.Total || v.Completion > v.Total ||
		v.Base < 0 || v.PerThousand < 0 {
		return errors.New("invalid desktop charge")
	}
	*c = DesktopCharge(v)
	return nil
}

func (c DesktopCharge) Usage() UsageMetrics {
	return UsageMetrics{PromptTokens: c.Prompt, CompletionTokens: c.Completion, TotalTokens: c.Total, BillableCalls: c.Calls}
}

// Use the same no-proxy, no-redirect client as the authenticated bridge.
// The private protocol never contacts a remote or user-configured endpoint.
func (m *Manager) desktopRequest(url, key, method string, data []byte, reply any) error {
	addr, err := netip.ParseAddrPort(strings.TrimPrefix(url, "http://"))
	if err != nil || url != "http://"+addr.String() || addr.Addr().String() != "127.0.0.1" || addr.Port() == 0 || len(key) != 64 {
		return errors.New("invalid desktop billing endpoint")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	req, err := http.NewRequestWithContext(ctx, method, url+"/mot/v1/desktop/charges", bytes.NewReader(data))
	if err != nil {
		return err
	}
	req.Header.Set("Authorization", "Bearer "+key)
	req.Header.Set("Content-Type", "application/json")
	resp, err := m.httpClient.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	raw, err := io.ReadAll(io.LimitReader(resp.Body, (1<<20)+1))
	if err != nil || resp.StatusCode != http.StatusOK || len(raw) > 1<<20 || json.Unmarshal(raw, reply) != nil {
		return errors.New("invalid desktop billing response")
	}
	return nil
}

func (m *Manager) PendingCharges(url, key, owner, provider string) ([]DesktopCharge, error) {
	var page struct {
		OK      bool            `json:"ok"`
		Owner   string          `json:"owner"`
		Charges []DesktopCharge `json:"charges"`
	}
	if err := m.desktopRequest(url, key, http.MethodGet, nil, &page); err != nil {
		return nil, err
	}
	if !page.OK || owner == "" || page.Owner != owner || page.Charges == nil || len(page.Charges) > desktopPage {
		return nil, errors.New("invalid desktop billing page")
	}
	seen := make(map[string]uint64)
	for _, charge := range page.Charges {
		if charge.UserID != owner || charge.ProviderID != provider || charge.Seq <= seen[charge.SessionID] {
			return nil, errors.New("incorrect desktop charge identity or order")
		}
		seen[charge.SessionID] = charge.Seq
	}
	return page.Charges, nil
}

func (m *Manager) ConfirmCharges(url, key string, charges []DesktopCharge) error {
	for len(charges) > 0 {
		n := min(len(charges), desktopPage)
		data, err := json.Marshal(charges[:n])
		if err != nil {
			return err
		}
		var reply struct {
			OK           bool `json:"ok"`
			Acknowledged int  `json:"acknowledged"`
		}
		if err := m.desktopRequest(url, key, http.MethodPost, data, &reply); err != nil {
			return err
		}
		if !reply.OK || reply.Acknowledged != n {
			return errors.New("incomplete desktop charge confirmation")
		}
		charges = charges[n:]
	}
	return nil
}
