package platform

import (
	"errors"
	"fmt"
	"log"
	"math"
	"strconv"
	"time"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/providerbridge"
)

// The balance, ledger and dedup index share a single file replacement.
// Check all three before applying a pending receipt or confirming one paid.
func (s *Store) validateDesktopLedger() error {
	type totals struct{ credited, spent int64 }
	accounts := make(map[string]totals)
	ids := make(map[string]bool)
	keys := make(map[string]bool)
	for _, entry := range s.data.Ledger {
		if entry.EntryID == "" || ids[entry.EntryID] || s.data.Users[entry.UserID] == nil {
			return errors.New("invalid desktop ledger identity")
		}
		ids[entry.EntryID] = true
		t, seen := accounts[entry.UserID]
		switch entry.Kind {
		case "signup_grant", "topup":
			if (seen && entry.Kind == "signup_grant") || entry.DeltaCredits <= 0 ||
				t.credited > math.MaxInt64-entry.DeltaCredits {
				return errors.New("invalid desktop credit")
			}
			t.credited += entry.DeltaCredits
		case "companion_usage":
			key := entry.SessionID + "|" + strconv.FormatUint(entry.ActivitySeq, 10)
			if entry.SessionID == "" || entry.ActivitySeq == 0 || entry.ProviderID != "mot-local" || entry.SlotID == "" ||
				!s.data.BilledTurns[key] || keys[key] || !entry.validDebit(t.credited-t.spent) {
				return errors.New("inconsistent desktop billing ledger")
			}
			keys[key] = true
			t.spent -= entry.DeltaCredits
		default:
			return errors.New("unknown desktop ledger entry")
		}
		if entry.BalanceAfter != t.credited-t.spent {
			return errors.New("inconsistent desktop balance history")
		}
		accounts[entry.UserID] = t
	}
	if len(keys) != len(s.data.BilledTurns) {
		return errors.New("orphaned desktop billing key")
	}
	for id, u := range s.data.Users {
		t := accounts[id]
		if id == "" || u == nil || u.UserID != id || u.TotalRecharged != t.credited ||
			u.TotalConsumed != t.spent || u.CreditBalance != t.credited-t.spent {
			return errors.New("inconsistent desktop account totals")
		}
	}
	return nil
}

func (e BillingEntry) validDebit(balance int64) bool {
	if e.DeltaCredits > 0 || e.DeltaCredits < -balance {
		return false
	}
	cost, err := CalculateTurnCost(e.BaseRate, e.TokenRate, providerbridge.UsageMetrics{
		PromptTokens: e.PromptTokens, CompletionTokens: e.CompletionTokens, TotalTokens: e.TotalTokens, BillableCalls: e.BillableCalls,
	})
	// Older desktop ledgers have no tariff or call count. Check their balance
	// chain but do not infer a price from the provider currently running.
	legacy := e.BaseRate == 0 && e.TokenRate == 0 && e.BillableCalls == 0
	return err == nil && (legacy || e.DeltaCredits == -min(cost, balance))
}

func (e BillingEntry) matchesUsage(u providerbridge.UsageMetrics, recovery *providerbridge.DesktopCharge) bool {
	return e.TotalTokens == u.TotalTokens && e.PromptTokens == u.PromptTokens && e.CompletionTokens == u.CompletionTokens &&
		e.BillableCalls == u.BillableCalls && (recovery == nil || (e.BaseRate == recovery.Base && e.TokenRate == recovery.PerThousand))
}

// Startup barrier: the launcher has not yet received any game or UI address.
// Never restore a login, a binding or a model command just to recover a bill.
func (g *Gateway) RecoverDesktopCharges() error {
	if !g.store.desktop || g.operatorID == "" {
		return errors.New("private billing requires a desktop operator")
	}
	p, ok := g.store.GetProvider("mot-local")
	if !ok {
		return errors.New("missing desktop provider")
	}
	deadline := time.Now().Add(30 * time.Second)
	last := make(map[string]uint64)
	for time.Now().Before(deadline) {
		page, err := g.bridge.PendingCharges(p.BaseURL, p.APIKey, g.operatorID, p.ProviderID)
		if err != nil {
			return fmt.Errorf("read pending desktop charges: %w", err)
		}
		if len(page) == 0 {
			return nil
		}
		for i := range page {
			c := &page[i]
			if c.Seq <= last[c.SessionID] {
				return errors.New("desktop charge confirmation did not advance")
			}
			last[c.SessionID] = c.Seq
			if _, err := CalculateTurnCost(c.Base, c.PerThousand, c.Usage()); err != nil {
				return err
			}
		}
		for i := range page {
			c := &page[i]
			if _, _, _, err := g.store.chargeAt(c.UserID, c.ProviderID, c.SlotID, c.SessionID, c.Seq, c.Usage(),
				"上次伴玩会话结算", false, c); err != nil {
				return fmt.Errorf("persist pending desktop charge: %w", err)
			}
		}
		if err := g.bridge.ConfirmCharges(p.BaseURL, p.APIKey, page); err != nil {
			return fmt.Errorf("confirm pending desktop charges: %w", err)
		}
	}
	return errors.New("desktop settlement startup deadline exceeded")
}

// Normal billing is authoritative. After the validated activity cursor has
// advanced, prune exactly those receipts. An interrupted ack is safe: the
// next launcher reconciles retained rows against the durable dedup index.
func (g *Gateway) confirmDesktopActivities(b providerbridge.SlotBinding, acts []providerbridge.ActivityRecord) {
	if !g.store.desktop || len(acts) == 0 || g.operatorID != b.UserID {
		return
	}
	p, ok := g.store.GetProvider(b.ProviderID)
	if !ok || b.ProviderURL != p.BaseURL || b.ProviderAPIKey != p.APIKey {
		return
	}
	rows := make([]providerbridge.DesktopCharge, 0, len(acts))
	for _, a := range acts {
		u := a.Usage
		if u.UnusedCancellation(a.GoalStatus) {
			continue
		}
		rows = append(rows, providerbridge.DesktopCharge{
			UserID: b.UserID, ProviderID: b.ProviderID, SlotID: b.SlotID, SessionID: b.ProviderSessionID, Seq: a.Seq,
			Prompt: u.PromptTokens, Completion: u.CompletionTokens, Total: u.TotalTokens, Calls: u.BillableCalls,
			Base: p.BaseCreditsPerCall, PerThousand: p.CreditsPer1KTokens,
		})
	}
	if err := g.bridge.ConfirmCharges(p.BaseURL, p.APIKey, rows); err != nil {
		log.Printf("[mot-platform] desktop_usage_ack_pending count=%d", len(rows))
	}
}
