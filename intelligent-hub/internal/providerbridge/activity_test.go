package providerbridge

import (
	"errors"
	"fmt"
	"strings"
	"testing"
)

func TestMissingActivityBlocksDebitUntilContiguousAcknowledgement(t *testing.T) {
	m := NewManager(nil, nil)
	b := &SlotBinding{SlotID: "s", ProviderSessionID: "p", TenantID: "tenant", UserID: "alice"}
	m.bindings["s"] = b
	record := func(seq int) string {
		return fmt.Sprintf(`{"seq":%d,"usage":{"prompt_tokens":10,"completion_tokens":2,"total_tokens":12,"billable_calls":1}}`, seq)
	}
	payload := func(latest int, rows ...string) string {
		return fmt.Sprintf(`{"ok":true,"result":{"provider_session_id":"p","tenant_id":"tenant","latest_seq":%d,"activities":[%s]}}`, latest, strings.Join(rows, ","))
	}
	first, second, third := record(1), record(2), record(3)
	full := payload(3, third, first, second)
	for _, invalid := range []string{
		payload(3, second, third), payload(3, first, third), payload(3, first, second), payload(3),
		payload(3, first, second, second, third), payload(0),
		strings.Replace(full, "tenant\"", "other\"", 1),
		strings.Replace(full, `"p"`, `"foreign"`, 1),
		strings.Replace(full, `"total_tokens":12`, `"total_tokens":-1`, 1),
		strings.Replace(full, `"billable_calls":1`, `"missing":0`, 1),
	} {
		acts, live, err := m.acceptActivities(b, *b, []byte(invalid))
		if !errors.Is(err, ErrMeteringPending) || live.MeteringError == "" || len(acts) != 0 {
			t.Fatalf("invalid range accepted: %s", invalid)
		}
		m.AcknowledgeActivity("s", "p", 1)
		m.AcknowledgeActivity("s", "p", 3)
		if b.LastMeteredSeq != 0 {
			t.Fatal("skipped gap")
		}
		if _, err := m.InvokeBoundSlot(*b, "command", "player_command"); !errors.Is(err, ErrMeteringPending) {
			t.Fatal("allowed invoke on gap")
		}
		if err := m.SetBoundState(*b, "active"); !errors.Is(err, ErrMeteringPending) {
			t.Fatal("allowed resume on gap")
		}
	}
	got, _, err := m.acceptActivities(b, *b, []byte(full))
	if err != nil || len(got) != 3 || got[0].Seq != 1 || got[2].Usage.TotalTokens != 12 {
		t.Fatalf("bad recovery: %+v %v", got, err)
	}
	m.AcknowledgeActivity("s", "p", 2)
	m.AcknowledgeActivity("s", "wrong", 1)
	if b.LastMeteredSeq != 0 {
		t.Fatal("acknowledged wrong position or session")
	}
	for _, act := range got {
		if b.MeteringError == "" {
			t.Fatal("premature recovery")
		}
		m.AcknowledgeActivity("s", "p", act.Seq)
	}
	if b.LastMeteredSeq != 3 || b.MeteringError != "" {
		t.Fatal("not recovered")
	}
	if replay, _, err := m.acceptActivities(b, *b, []byte(full)); err != nil || len(replay) != 0 {
		t.Fatal("redelivered committed activity")
	}
}

func TestBindingOwnerAndGenerationAreCheckedBeforeDispatch(t *testing.T) {
	m := NewManager(nil, nil)
	b := &SlotBinding{SlotID: "s", UserID: "alice", TenantID: "alice", ProviderSessionID: "old"}
	m.bindings["s"] = b
	if err := m.DetachOwnedSlot("s", "bob"); !errors.Is(err, ErrSlotOwner) {
		t.Fatal(err)
	}
	if _, err := m.AttachSlot(AttachRequest{SlotID: "s", UserID: "bob", TenantID: "bob", ProviderURL: "http://127.0.0.1:12345"}); !errors.Is(err, ErrSlotOwner) {
		t.Fatal(err)
	}
	fresh := *b
	fresh.ProviderSessionID = "new"
	m.bindings["s"] = &fresh
	if acts, live, err := m.acceptActivities(b, *b, []byte("malformed")); err != nil || live != nil || acts != nil {
		t.Fatal("stale reply adopted")
	}
	if _, err := m.InvokeBoundSlot(*b, "command", "player_command"); err == nil || err.Error() != "slot binding changed" {
		t.Fatal(err)
	}
	if err := m.SetBoundState(*b, "suspended"); err == nil || err.Error() != "slot binding changed" {
		t.Fatal(err)
	}
	if len(m.changes) != 0 {
		t.Fatal("slot operation leaked a lock")
	}
}
