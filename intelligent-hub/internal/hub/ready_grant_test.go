package hub

import (
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/jcs"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
	"testing"
)

func TestReadyGrantDecision(t *testing.T) {
	f := model.FrozenScope{CoreID: "c", PlayerID: "p", GameInstanceID: "g", SlotID: "s", RoleKind: "companion", BillingMode: "player_metered", CapabilityTableDigest: "cap"}
	d, err := jcs.DigestSHA256("g2a.scope.v1", f)
	if err != nil {
		t.Fatal(err)
	}
	base := store.SessionRecord{Scope: f, ScopeDigest: d, CallerCoreID: "c", State: "active", PlayerOnline: true, LeaseDeadlineMs: 2}
	slot := store.SlotRecord{PlayerID: "p", GameInstanceID: "g", SlotID: "s", RoleKind: f.RoleKind, BillingMode: f.BillingMode, CapabilityTableDigest: "cap", PlayerOnline: true}
	if !readyGrant(&base, &slot, "c", 1) {
		t.Fatal("valid grant not ready")
	}
	for _, state := range []string{"", "unknown", "disconnected_grace", "paused_awaiting_player", "closed"} {
		s := base
		s.State = state
		if readyGrant(&s, &slot, "c", 1) {
			t.Fatalf("unexpected grant for %q", state)
		}
	}
	for _, change := range []func(*store.SlotRecord){
		func(s *store.SlotRecord) { s.PlayerID = "other" }, func(s *store.SlotRecord) { s.GameInstanceID = "other" },
		func(s *store.SlotRecord) { s.CapabilityTableDigest = "other" }, func(s *store.SlotRecord) { s.PlayerOnline = false },
		func(s *store.SlotRecord) { s.Disabled = true },
	} {
		s := slot
		change(&s)
		if readyGrant(&base, &s, "c", 1) {
			t.Fatal("changed slot remained ready")
		}
	}
	if readyGrant(&base, nil, "c", 1) || readyGrant(&base, &slot, "other", 1) || readyGrant(&base, &slot, "c", 2) {
		t.Fatal("invalid binding or expired lease")
	}
	base.Scope.AllowChat = true
	if readyGrant(&base, &slot, "c", 1) {
		t.Fatal("scope drift")
	}
}
