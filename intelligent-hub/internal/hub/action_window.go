package hub

import (
	"crypto/sha256"
	"encoding/hex"
	"slices"
	"strings"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

// Negotiated text-to-action ownership; not an expansion of the frozen scope.
const companionActionWindowExtension = "org.mot.companion.action-window.v1"

func explicitPendingActionWithdrawal(text string) bool {
	clauses := strings.FieldsFunc(strings.ToLower(strings.TrimSpace(text)), func(r rune) bool {
		return strings.ContainsRune("，,。.!！？?;；\n", r)
	})
	for i, clause := range clauses {
		switch strings.TrimSpace(clause) {
		case "撤回刚才没执行的那步", "撤回刚才未执行的操作", "撤回刚才未执行的动作",
			"cancel the previous pending move", "cancel my last unexecuted move":
			return true
		case "先别操作", "先不要操作", "don't move yet", "do not move yet":
			if i != 0 {
				return false
			}
		default:
			return false
		}
	}
	return false
}

func consumeWithdrawalReceipt(s *store.SessionRecord, requestID string) bool {
	sum := sha256.Sum256([]byte(requestID))
	key := hex.EncodeToString(sum[:])
	if slices.Contains(s.RecentWithdrawalReceipts, key) {
		return false
	}
	const recentWithdrawalLimit = 64
	if len(s.RecentWithdrawalReceipts) == recentWithdrawalLimit {
		s.RecentWithdrawalReceipts = s.RecentWithdrawalReceipts[1:]
	}
	s.RecentWithdrawalReceipts = append(s.RecentWithdrawalReceipts, key)
	return true
}

func queueActionWindowCurrent(s *store.SessionRecord, q model.MethodCallQueue) bool {
	if !containsString(s.NegotiatedExtensions, companionActionWindowExtension) {
		return true // Explicit legacy mode. No remote withdrawal guarantee.
	}
	return s.ActionWindow != "" && q.ActionWindow == s.ActionWindow
}
