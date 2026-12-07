package hub

import (
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/jcs"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

// Called under the store lock, before renewing a lease. A ready session does
// not imply any particular game move is ready (terminal boards are valid).
func readyGrant(s *store.SessionRecord, slot *store.SlotRecord, caller string, now int64) bool {
	if s == nil || slot == nil || s.State != "active" || !s.PlayerOnline || s.LocalFallbackActivated ||
		s.LeaseDeadlineMs <= now || !slot.PlayerOnline || slot.Disabled || caller == "" ||
		s.CallerCoreID != caller || s.Scope.CoreID != caller {
		return false
	}
	f := s.Scope
	if f.SlotID == "" || f.SlotID != slot.SlotID || f.PlayerID == "" || f.PlayerID != slot.PlayerID ||
		f.GameInstanceID == "" || f.GameInstanceID != slot.GameInstanceID || f.RoleKind == "" || f.RoleKind != slot.RoleKind ||
		f.BillingMode == "" || f.BillingMode != slot.BillingMode || f.CapabilityTableDigest == "" || f.CapabilityTableDigest != slot.CapabilityTableDigest {
		return false
	}
	digest, err := jcs.DigestSHA256("g2a.scope.v1", f)
	return err == nil && digest == s.ScopeDigest
}
