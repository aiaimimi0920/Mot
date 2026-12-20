package providerbridge

import (
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
)

func TestPaidReceiptRejectsMisattributionAndNeverFallsBack(t *testing.T) {
	const id = "0123456789abcdef0123456789abcdef"
	var response atomic.Value
	var calls atomic.Int32
	peer := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		calls.Add(1)
		var req map[string]string
		if json.NewDecoder(r.Body).Decode(&req) != nil || req["request_id"] != id || len(req) != 2 {
			t.Error("invalid outgoing command")
		}
		switch r.URL.Path {
		case "/mot/v1/sessions/p/command-receipt":
			if req["command_digest"] == "" || req["command"] != "" {
				t.Error("receipt query disclosed a command")
			}
		case "/mot/v1/sessions/p/commands":
			if req["command"] != "打开" {
				t.Error("missing command")
			}
		default:
			t.Error("unsafe fallback")
		}
		fmt.Fprint(w, response.Load().(string))
	}))
	defer peer.Close()
	m := NewManager(nil, nil)
	b := &SlotBinding{SlotID: "s", UserID: "alice", ProviderURL: peer.URL, ProviderSessionID: "p", G2ASessionID: "g"}
	m.bindings["s"] = b
	if _, err := m.InvokeSlot("s", "打开", "player_command"); err == nil || calls.Load() != 0 {
		t.Fatal("accepted unkeyed paid command")
	}
	const receipt = `{"ok":true,"request_id":"0123456789abcdef0123456789abcdef","command_digest":"DIGEST","replayed":true,
		"result":{"provider_session_id":"p","g2a_session_id":"g","goal_id":"goal","activity_seq":1,"trigger":"player_command",
		"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2,"billable_calls":1}}}`
	valid := strings.Replace(receipt, "DIGEST", fmt.Sprintf("sha256:%x", sha256.Sum256([]byte("mot.command.v1\x00打开"))), 1)
	for _, tc := range []struct{ from, to string }{
		{id, "wrong"}, {"sha256:", "other:"}, {"\"g\"", "\"other\""}, {"\"p\"", "\"other\""},
		{"\"activity_seq\":1", "\"activity_seq\":0"}, {"\"replayed\":true", "\"replayed\":false"},
		{"\"replayed\":true,", ""}, {"\"billable_calls\":1", "\"billable_calls\":-1"},
	} {
		response.Store(strings.Replace(valid, tc.from, tc.to, 1))
		before := calls.Load()
		if _, err := m.PaidCommand(*b, id, "打开", true); err == nil || calls.Load() != before+1 {
			t.Fatalf("invalid receipt accepted or retried: %q", tc.from)
		}
	}
	response.Store(valid)
	for _, lookup := range []bool{false, true} {
		if v, err := m.PaidCommand(*b, id, "打开", lookup); err != nil || !v.Replayed || v.ActivitySeq != 1 {
			t.Fatalf("valid replay: %v", err)
		}
	}
}
