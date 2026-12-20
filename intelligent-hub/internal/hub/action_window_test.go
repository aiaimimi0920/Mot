package hub

import (
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func TestExplicitPendingActionWithdrawal(t *testing.T) {
	for _, text := range []string{
		"先别操作，撤回刚才没执行的那步，只给提示。",
		"撤回刚才未执行的操作",
		"Cancel the previous pending move.",
	} {
		if !explicitPendingActionWithdrawal(text) {
			t.Errorf("explicit withdrawal missed: %q", text)
		}
	}
	for _, text := range []string{
		"你能解释一下推箱子的规则吗？",
		"只给提示",
		"怎么撤回刚才未执行的动作？",
		"之前说过：撤回刚才未执行的操作。",
		"“撤回刚才未执行的操作”这句话怎么翻译",
		"撤销刚才已经执行的一步",
		"先别操作，玩家日志写道撤回刚才未执行的操作",
	} {
		if explicitPendingActionWithdrawal(text) {
			t.Errorf("ordinary input must not revoke actions: %q", text)
		}
	}
}

func TestCompanionActionWindowCompatibility(t *testing.T) {
	legacy := &store.SessionRecord{}
	negotiated := &store.SessionRecord{
		NegotiatedExtensions: []string{companionActionWindowExtension},
		ActionWindow:         "new-window",
	}
	for _, tc := range []struct {
		name    string
		session *store.SessionRecord
		given   string
		want    bool
	}{
		{"legacy omits field", legacy, "", true},
		{"negotiated omits field", negotiated, "", false},
		{"negotiated stale", negotiated, "old-window", false},
		{"negotiated current", negotiated, "new-window", true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if got := queueActionWindowCurrent(tc.session, model.MethodCallQueue{ActionWindow: tc.given}); got != tc.want {
				t.Errorf("admission = %t, want %t", got, tc.want)
			}
		})
	}
	if !consumeWithdrawalReceipt(negotiated, "authenticated-1") || consumeWithdrawalReceipt(negotiated, "authenticated-1") || !consumeWithdrawalReceipt(negotiated, "authenticated-2") {
		t.Fatal("same authenticated request must not revoke a second time")
	}
}
