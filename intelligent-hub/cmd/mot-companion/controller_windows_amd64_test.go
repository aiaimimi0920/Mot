package main

import (
	"context"
	"errors"
	"io"
	"net/http"
	"strings"
	"testing"
	"time"
)

type controllerTransport func(*http.Request) (*http.Response, error)

func (f controllerTransport) RoundTrip(req *http.Request) (*http.Response, error) { return f(req) }

const muted = `{"ok":true,"service":"mot-voiced","interaction_mode":"off","controller_epoch":1,"mic_hw_active":false}`

func TestStartupStatusOnlyRetriesOneTransportTimeout(t *testing.T) {
	for _, test := range []struct {
		name  string
		steps []string
		want  string
	}{
		{"late", []string{"timeout", strings.Replace(muted, ":1,", ":0,", 1), muted}, ""},
		{"twice", []string{"timeout", "timeout"}, "status timeout"},
		{"transport", []string{"connection"}, "transport"},
		{"denied", []string{"403"}, "startup check failed"},
		{"truncated", []string{muted[:len(muted)-1]}, "startup check failed"},
		{"missing mic", []string{strings.Replace(muted, "false", "null", 1)}, "startup check failed"},
		{"live mic", []string{"timeout", strings.Replace(muted, "false", "true", 1)}, "startup check failed"},
		{"invalid ok", []string{strings.Replace(muted, "true", "false", 1)}, "startup check failed"},
		{"oversized", []string{muted + strings.Repeat(" ", 2<<20)}, "startup check failed"},
	} {
		t.Run(test.name, func(t *testing.T) {
			calls := 0
			client := &http.Client{Transport: controllerTransport(func(req *http.Request) (*http.Response, error) {
				calls++
				if calls > len(test.steps) || req.Method != "GET" || req.URL.Path != "/voice/v1/status" ||
					req.Header.Get("Authorization") != "Bearer private-key" {
					t.Error("unexpected request")
					return nil, errors.New("unexpected")
				}
				body := test.steps[calls-1]
				code := 200
				switch body {
				case "timeout":
					return nil, context.DeadlineExceeded
				case "connection":
					return nil, errors.New("do not log private-key")
				case "403":
					code, body = 403, muted
				}
				return &http.Response{StatusCode: code, Body: io.NopCloser(strings.NewReader(body))}, nil
			})}
			l := launcher{keys: credentials{admin: "private-key"}}
			err := l.checkController("http://127.0.0.1:1", client)
			if calls != len(test.steps) || (err == nil) != (test.want == "") ||
				(err != nil && (!strings.Contains(err.Error(), test.want) || strings.Contains(err.Error(), "private-key"))) {
				t.Fatalf("calls=%d err=%v", calls, err)
			}
		})
	}
}

func TestControllerCancelsStalledRequestOnSharedDeadlineOrChildExit(t *testing.T) {
	for _, exit := range []bool{false, true} {
		deadline := make(chan time.Time, 1)
		l := launcher{deadline: deadline, exits: make(chan error, 1)}
		canceled := make(chan struct{})
		client := &http.Client{Transport: controllerTransport(func(req *http.Request) (*http.Response, error) {
			if exit {
				l.exits <- errors.New("game exited")
			} else {
				deadline <- time.Now()
			}
			select {
			case <-req.Context().Done():
				close(canceled)
				return nil, req.Context().Err()
			case <-time.After(3 * time.Second):
				return nil, errors.New("request outlived startup")
			}
		})}
		err := l.checkController("http://127.0.0.1:1", client)
		if err == nil || (exit && err.Error() != "game exited") || (!exit && !strings.Contains(err.Error(), "did not connect")) {
			t.Fatalf("exit=%t err=%v", exit, err)
		}
		select {
		case <-canceled:
		case <-time.After(3 * time.Second):
			t.Fatal("pending GET not canceled")
		}
	}
}
