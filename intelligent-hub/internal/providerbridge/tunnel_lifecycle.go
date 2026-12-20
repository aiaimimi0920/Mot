package providerbridge

import (
	"context"
	"errors"
	"strings"
	"time"
)

type tunnelKey struct {
	baseURL string
	hubID   string
}

type activeTunnel struct {
	tunnelKey
	ctx    context.Context
	cancel context.CancelFunc
	token  string

	// Protected by Manager.mu. Each disconnected generation has its own
	// notification. A notification alone is never permission to open a session.
	ready     chan struct{}
	streaming bool
	opened    bool
	rejected  bool
	opening   int
}

func (m *Manager) setStreaming(t *activeTunnel, connected bool) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.tunnels[t.tunnelKey] != t || t.streaming == connected {
		return
	}
	t.streaming = connected
	if connected {
		t.opened = true
		close(t.ready)
	} else {
		t.ready = make(chan struct{})
	}
}

func (m *Manager) boundLocked(key tunnelKey) bool {
	for _, b := range m.bindings {
		if b.ProviderURL == key.baseURL && b.HubID == key.hubID {
			return true
		}
	}
	return false
}

// Never loop on a refused initial credential. A connected slot still owns
// its event subscriptions across transient disconnects.
func (m *Manager) rejectUnbound(t *activeTunnel) bool {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.tunnels[t.tunnelKey] != t || t.opened {
		return false
	}
	t.rejected = true
	delete(m.tunnels, t.tunnelKey)
	t.cancel()
	return true
}

func (m *Manager) retireUnusedLocked(t *activeTunnel) {
	if t != nil && m.tunnels[t.tunnelKey] == t && t.opening == 0 && !m.boundLocked(t.tunnelKey) {
		delete(m.tunnels, t.tunnelKey)
		t.cancel()
	}
}

func (m *Manager) releaseOpening(t *activeTunnel) {
	m.mu.Lock()
	defer m.mu.Unlock()
	t.opening--
	m.retireUnusedLocked(t)
}

// The caller holds one opening reference until it publishes a binding or
// aborts the open. Other slots must not rotate credentials under a live RPC.
func (m *Manager) ensureTunnel(baseURL, relayToken, hubID string, allowInsecure bool) (*activeTunnel, error) {
	clean, err := validateProviderURL(baseURL, relayToken, allowInsecure)
	if err != nil {
		return nil, err
	}
	key := tunnelKey{clean, hubID}
	token := strings.TrimSpace(relayToken)
	m.mu.Lock()
	if m.closed {
		m.mu.Unlock()
		return nil, errors.New("provider bridge closed")
	}
	t := m.tunnels[key]
	if t != nil && t.token != token {
		m.mu.Unlock()
		return nil, errors.New("provider relay credential conflict")
	}
	timeout := 3 * time.Second
	if t == nil {
		timeout = 4 * time.Second
		ctx, cancel := context.WithCancel(context.Background())
		t = &activeTunnel{tunnelKey: key, ctx: ctx, cancel: cancel, token: token, ready: make(chan struct{})}
		m.tunnels[key] = t
		go m.runBidirectionalTunnel(t)
	}
	t.opening++
	m.mu.Unlock()

	timer := time.NewTimer(timeout)
	defer timer.Stop()
	for {
		m.mu.Lock()
		if m.closed || m.tunnels[key] != t {
			rejected := t.rejected
			m.mu.Unlock()
			m.releaseOpening(t)
			if rejected {
				return nil, errors.New("provider relay authorization rejected")
			}
			return nil, errors.New("provider bridge closed")
		}
		ready, streaming := t.ready, t.streaming
		m.mu.Unlock()
		if streaming {
			return t, nil
		}
		select {
		case <-ready:
		case <-t.ctx.Done():
		case <-timer.C:
			m.releaseOpening(t)
			return nil, errors.New("provider relay tunnel timed out connecting")
		}
	}
}
