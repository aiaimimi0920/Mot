package hub

import "sync"

// WakeBroadcaster coalesces notifications without waiting for any consumer.
// Its zero value is ready to use.
type WakeBroadcaster struct {
	mu   sync.Mutex
	subs map[chan struct{}]struct{}
}

func (b *WakeBroadcaster) Subscribe() (<-chan struct{}, func()) {
	ch := make(chan struct{}, 1)
	b.mu.Lock()
	if b.subs == nil {
		b.subs = make(map[chan struct{}]struct{})
	}
	b.subs[ch] = struct{}{}
	b.mu.Unlock()
	// Unsubscribing removes this receiver without sending a spurious wake.
	return ch, func() {
		b.mu.Lock()
		delete(b.subs, ch)
		b.mu.Unlock()
	}
}

func (b *WakeBroadcaster) Notify() {
	b.mu.Lock()
	defer b.mu.Unlock()
	for ch := range b.subs {
		select {
		case ch <- struct{}{}:
		default:
		}
	}
}
