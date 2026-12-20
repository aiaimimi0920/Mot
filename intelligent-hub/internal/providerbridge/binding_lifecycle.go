package providerbridge

import (
	"errors"
	"sync"
)

var (
	ErrSlotOwner       = errors.New("slot belongs to a different account")
	ErrMeteringPending = errors.New("slot has unresolved metering records")
)

// Serialize open/replace/close for a single slot, without holding the manager
// lock across a network operation or blocking requests on other slots.
type slotChange struct {
	mu   sync.Mutex
	refs int
}

func (m *Manager) lockSlot(slotID string) func() {
	m.mu.Lock()
	c := m.changes[slotID]
	if c == nil {
		c = &slotChange{}
		m.changes[slotID] = c
	}
	c.refs++
	m.mu.Unlock()
	c.mu.Lock()
	return func() {
		c.mu.Unlock()
		m.mu.Lock()
		c.refs--
		if c.refs == 0 {
			delete(m.changes, slotID)
		}
		m.mu.Unlock()
	}
}

func (m *Manager) DetachSlot(slotID string) error {
	return m.DetachOwnedSlot(slotID, "")
}

func (m *Manager) DetachOwnedSlot(slotID, userID string) error {
	unlock := m.lockSlot(slotID)
	defer unlock()
	return m.detachLocked(slotID, userID)
}

func (m *Manager) detachLocked(slotID, userID string) error {
	m.mu.Lock()
	b := m.bindings[slotID]
	if b == nil {
		m.mu.Unlock()
		return nil
	}
	if b.UserID != userID {
		m.mu.Unlock()
		return ErrSlotOwner
	}
	if b.MeteringError != "" {
		m.mu.Unlock()
		return ErrMeteringPending
	}
	m.mu.Unlock()
	if err := m.deleteProviderSession(b); err != nil {
		return err
	}
	m.mu.Lock()
	if m.bindings[slotID] == b {
		delete(m.bindings, slotID)
		m.retireUnusedLocked(m.tunnels[tunnelKey{b.ProviderURL, b.HubID}])
	}
	m.mu.Unlock()
	return nil
}
