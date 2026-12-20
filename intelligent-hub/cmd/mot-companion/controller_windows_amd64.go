package main

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"net"
	"net/http"
	"time"
)

func (l *launcher) waitController(voice string) error {
	client := &http.Client{Transport: &http.Transport{Proxy: nil}, Timeout: 5 * time.Second,
		CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	return l.checkController(voice, client)
}

// The original launcher deadline and child lifetime also cover a stalled GET.
func (l *launcher) checkController(voice string, client *http.Client) error {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, voice+"/voice/v1/status", nil)
	if err != nil {
		return err
	}
	req.Header.Set("Authorization", "Bearer "+l.keys.admin)
	done := make(chan error, 1)
	go func() {
		defer client.CloseIdleConnections()
		done <- pollController(client, req)
	}()
	select {
	case <-l.deadline:
		return errors.New("game did not connect to the private voice controller")
	case err := <-l.exits:
		if err == nil {
			return errors.New("game closed during startup")
		}
		return err
	case err := <-done:
		return err
	}
}

func pollController(client *http.Client, req *http.Request) error {
	retried := false
	for {
		res, err := client.Do(req)
		if err != nil {
			// A single timeout before any response may be transient. Never
			// retry an HTTP rejection, a partial response, or a child exit.
			var timeout net.Error
			if !errors.As(err, &timeout) || !timeout.Timeout() {
				return errors.New("private voice service unavailable: transport")
			}
			if retried {
				return errors.New("private voice service unavailable: status timeout")
			}
			retried = true
		} else {
			ready, err := mutedController(res)
			if err != nil || ready {
				return err
			}
		}
		select {
		case <-req.Context().Done():
			return req.Context().Err()
		case <-time.After(150 * time.Millisecond):
		}
	}
}

func mutedController(res *http.Response) (bool, error) {
	defer res.Body.Close()
	var status struct {
		OK         bool   `json:"ok"`
		Service    string `json:"service"`
		Mode       string `json:"interaction_mode"`
		Controller uint64 `json:"controller_epoch"`
		Mic        *bool  `json:"mic_hw_active"`
	}
	const limit = 2 << 20
	raw, err := io.ReadAll(io.LimitReader(res.Body, limit+1))
	if err != nil || len(raw) > limit || res.StatusCode != 200 || json.Unmarshal(raw, &status) != nil ||
		!status.OK || status.Service != "mot-voiced" || status.Mode != "off" || status.Mic == nil || *status.Mic {
		return false, errors.New("voice access or muted startup check failed")
	}
	return status.Controller > 0, nil
}
