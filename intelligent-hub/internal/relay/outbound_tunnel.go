package relay

import (
	"bufio"
	"bytes"
	"context"
	"crypto/tls"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"sync"
	"time"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/transportpolicy"
)

type DownlinkRequestFrame struct {
	TunnelReqID string          `json:"tunnel_req_id"`
	CoreBearer  string          `json:"core_bearer"`
	Body        json.RawMessage `json:"body"`
}

type UplinkFrame struct {
	Kind        string               `json:"kind"` // "reply" | "event"
	TunnelReqID string               `json:"tunnel_req_id,omitempty"`
	HTTPStatus  int                  `json:"http_status,omitempty"`
	RetryAfter  string               `json:"retry_after,omitempty"`
	Reply       json.RawMessage      `json:"reply,omitempty"`
	Event       *model.EventEnvelope `json:"event,omitempty"`
}

// OutboundCloudTunnel implements G2A Section 2.2 Row 3 ("NAT Outbound Connection Mode"):
// A client Intelligent Hub behind a home firewall dials outbound to a Cloud Relay / Computation Core,
// forwarding Core Interface calls concurrently (zero head-of-line blocking on sustained steps) and
// streaming SSE events without opening ANY inbound port on the player's network.
type OutboundCloudTunnel struct {
	relayBaseURL string
	hubID        string
	relayToken   string
	coreHandler  http.Handler
	engine       *hub.Engine
	httpClient   *http.Client
	streamClient *http.Client
	sem          chan struct{}

	subMu              sync.Mutex
	subscribedSessions map[string]context.CancelFunc
	lastForwardedEvID  map[string]string
}

func NewOutboundCloudTunnel(relayBaseURL, hubID, relayToken string, coreHandler http.Handler, engine *hub.Engine) *OutboundCloudTunnel {
	pooledTransport := &http.Transport{
		Proxy:               nil,
		TLSClientConfig:     &tls.Config{MinVersion: tls.VersionTLS13},
		MaxIdleConns:        64,
		MaxIdleConnsPerHost: 32,
		IdleConnTimeout:     90 * time.Second,
	}
	return &OutboundCloudTunnel{
		relayBaseURL:       strings.TrimRight(relayBaseURL, "/"),
		hubID:              hubID,
		relayToken:         relayToken,
		coreHandler:        coreHandler,
		engine:             engine,
		httpClient:         &http.Client{Timeout: 10 * time.Second, Transport: pooledTransport, CheckRedirect: transportpolicy.RejectRedirect},
		streamClient:       &http.Client{Transport: &http.Transport{Proxy: nil, TLSClientConfig: &tls.Config{MinVersion: tls.VersionTLS13}}, CheckRedirect: transportpolicy.RejectRedirect},
		sem:                make(chan struct{}, 64),
		subscribedSessions: make(map[string]context.CancelFunc),
		lastForwardedEvID:  make(map[string]string),
	}
}

func (t *OutboundCloudTunnel) Start(ctx context.Context) error {
	if err := transportpolicy.ValidateEndpoint(t.relayBaseURL, t.relayToken); err != nil {
		return err
	}
	go t.downlinkLoop(ctx)
	return nil
}

func (t *OutboundCloudTunnel) cancelAllSessionForwarders() {
	t.subMu.Lock()
	defer t.subMu.Unlock()
	for sid, cancel := range t.subscribedSessions {
		cancel()
		delete(t.subscribedSessions, sid)
	}
}

func (t *OutboundCloudTunnel) downlinkLoop(ctx context.Context) {
	defer t.cancelAllSessionForwarders()

	downURL := fmt.Sprintf("%s/g2a/v1/relay/down?hub_id=%s", t.relayBaseURL, url.QueryEscape(t.hubID))
	for {
		if ctx.Err() != nil {
			return
		}
		req, err := http.NewRequestWithContext(ctx, http.MethodGet, downURL, nil)
		if err != nil {
			return
		}
		req.Header.Set("Accept", "text/event-stream")
		if t.relayToken != "" {
			req.Header.Set("Authorization", "Bearer "+t.relayToken)
		}

		resp, err := t.streamClient.Do(req)
		if err != nil {
			select {
			case <-ctx.Done():
				return
			case <-time.After(250 * time.Millisecond):
				continue
			}
		}
		if resp.StatusCode != http.StatusOK {
			_, _ = io.Copy(io.Discard, io.LimitReader(resp.Body, 4096))
			_ = resp.Body.Close()
			select {
			case <-ctx.Done():
				return
			case <-time.After(500 * time.Millisecond):
				continue
			}
		}

		reader := bufio.NewReader(resp.Body)
		var dataLines []string
		for {
			line, readErr := reader.ReadString('\n')
			if readErr != nil {
				_ = resp.Body.Close()
				break
			}
			line = strings.TrimRight(line, "\r\n")
			if line == "" {
				if len(dataLines) > 0 {
					joined := strings.Join(dataLines, "\n")
					dataLines = dataLines[:0]
					// Dispatch concurrently so sustained queue.submit never blocks session.heartbeat or queue.cancel!
					select {
					case t.sem <- struct{}{}:
					case <-ctx.Done():
						_ = resp.Body.Close()
						return
					}
					go func(payload string) {
						defer func() { <-t.sem }()
						t.handleDownlinkFrame(ctx, payload)
					}(joined)
				}
			} else if strings.HasPrefix(line, "data:") {
				dataLines = append(dataLines, strings.TrimLeft(line[5:], " "))
			}
		}
	}
}

func (t *OutboundCloudTunnel) handleDownlinkFrame(ctx context.Context, rawJSON string) {
	var frame DownlinkRequestFrame
	if err := json.Unmarshal([]byte(rawJSON), &frame); err != nil || frame.TunnelReqID == "" {
		return
	}

	rec := httptest.NewRecorder()
	httpReq, err := http.NewRequestWithContext(ctx, http.MethodPost, "/g2a/v1/core", bytes.NewReader(frame.Body))
	if err != nil {
		return
	}
	httpReq.Header.Set("Content-Type", "application/json")
	if frame.CoreBearer != "" {
		httpReq.Header.Set("Authorization", "Bearer "+frame.CoreBearer)
	}
	t.coreHandler.ServeHTTP(rec, httpReq)

	respBytes := rec.Body.Bytes()
	var replyEnv model.ReplyEnvelope
	// The Core handler validates bearer ownership before any session operation.
	// Rejected envelopes also echo caller-supplied session_id and MUST NOT grant
	// a relay subscription.
	if err := json.Unmarshal(respBytes, &replyEnv); err == nil &&
		rec.Code >= 200 && rec.Code < 300 && replyEnv.Acceptance == model.AcceptanceAccepted &&
		replyEnv.Error == nil && replyEnv.SessionID != nil {
		sid := *replyEnv.SessionID
		if sid != "" {
			t.subMu.Lock()
			if _, exists := t.subscribedSessions[sid]; !exists {
				subCtx, cancel := context.WithCancel(ctx)
				t.subscribedSessions[sid] = cancel
				go t.forwardSessionEventsUplink(subCtx, sid)
			}
			t.subMu.Unlock()
		}
	}

	_ = t.postUplink(ctx, UplinkFrame{
		Kind:        "reply",
		TunnelReqID: frame.TunnelReqID,
		HTTPStatus:  rec.Code,
		RetryAfter:  rec.Header().Get("Retry-After"),
		Reply:       json.RawMessage(respBytes),
	})
}

func (t *OutboundCloudTunnel) forwardSessionEventsUplink(ctx context.Context, sessionID string) {
	t.subMu.Lock()
	cursor := t.lastForwardedEvID[sessionID]
	t.subMu.Unlock()
	ch, unsub := t.engine.PushStream().SubscribeAfter(sessionID, cursor != "", cursor)
	defer func() {
		unsub()
		t.subMu.Lock()
		delete(t.subscribedSessions, sessionID)
		t.subMu.Unlock()
	}()
	for {
		select {
		case <-ctx.Done():
			return
		case ev, ok := <-ch:
			if !ok {
				return
			}
			evCopy := ev
			// Never advance past an unacknowledged event. Retain and retry the
			// same event_id; the relay can deduplicate ambiguous HTTP delivery.
			for t.postUplink(ctx, UplinkFrame{Kind: "event", Event: &evCopy}) != nil {
				select {
				case <-ctx.Done():
					return
				case <-time.After(250 * time.Millisecond):
				}
			}
			if ev.EventID != "" {
				t.subMu.Lock()
				t.lastForwardedEvID[sessionID] = ev.EventID
				if ev.Event == "session.closed" {
					delete(t.lastForwardedEvID, sessionID)
				}
				t.subMu.Unlock()
			}
			if ev.Event == "session.closed" {
				return
			}
		}
	}
}

func (t *OutboundCloudTunnel) postUplink(ctx context.Context, up UplinkFrame) error {
	raw, err := json.Marshal(up)
	if err != nil {
		return err
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, fmt.Sprintf("%s/g2a/v1/relay/up?hub_id=%s", t.relayBaseURL, url.QueryEscape(t.hubID)), bytes.NewReader(raw))
	if err != nil {
		return err
	}
	req.Header.Set("Content-Type", "application/json")
	if t.relayToken != "" {
		req.Header.Set("Authorization", "Bearer "+t.relayToken)
	}
	resp, err := t.httpClient.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		_, _ = io.Copy(io.Discard, io.LimitReader(resp.Body, 4096))
		return fmt.Errorf("relay uplink returned HTTP %d", resp.StatusCode)
	}
	_, err = io.Copy(io.Discard, io.LimitReader(resp.Body, 4096))
	return err
}
