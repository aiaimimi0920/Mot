package platform

import (
	"errors"
	"math"
	"math/bits"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/providerbridge"
)

// Compute the ceiling once per turn. Avoid float rounding near 2^53, and
// never let an overflowing external price or token count become a small debit.
func CalculateTurnCost(base, perThousand int64, u providerbridge.UsageMetrics) (int64, error) {
	if base < 0 || perThousand < 0 || u.TotalTokens < 0 || u.BillableCalls < 0 ||
		u.PromptTokens < 0 || u.CompletionTokens < 0 || u.PromptTokens > u.TotalTokens || u.CompletionTokens > u.TotalTokens {
		return 0, errors.New("invalid rate or usage")
	}
	calls := max(u.BillableCalls, 1)
	hi, lo := bits.Mul64(uint64(u.TotalTokens), uint64(perThousand))
	if hi >= 1000 || base > math.MaxInt64/calls {
		return 0, errors.New("usage charge overflow")
	}
	tokenCost, remainder := bits.Div64(hi, lo, 1000)
	callCost := calls * base
	available := uint64(math.MaxInt64 - callCost)
	if tokenCost > available || (tokenCost == available && remainder != 0) {
		return 0, errors.New("usage charge overflow")
	}
	if remainder != 0 {
		tokenCost++
	}
	total := callCost + int64(tokenCost)
	if total == 0 && (base > 0 || perThousand > 0) {
		return 1, nil
	}
	return total, nil
}
