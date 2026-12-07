package main

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"
)

func TestShutdownCancelsLongLivedServerRequests(t *testing.T) {
	finished := make(chan struct{})
	server := httptest.NewUnstartedServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/event-stream")
		w.WriteHeader(http.StatusOK)
		w.(http.Flusher).Flush()
		<-r.Context().Done()
		close(finished)
	}))
	cancel := configureServerCancellation(server.Config)
	defer cancel()
	server.Start()
	defer server.Close()
	response, err := server.Client().Get(server.URL)
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	if err := shutdownServers(cancel, server.Config); err != nil {
		t.Fatalf("SSE request prevented graceful shutdown: %v", err)
	}
	select {
	case <-finished:
	default:
		t.Fatal("server request did not observe shutdown cancellation")
	}
}

func TestShutdownTimeoutIsReturnedToCaller(t *testing.T) {
	release := make(chan struct{})
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.WriteHeader(http.StatusOK)
		w.(http.Flusher).Flush()
		<-release
	}))
	defer server.Close()
	defer close(release)
	response, err := server.Client().Get(server.URL)
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	if err := shutdownServersWithin(20*time.Millisecond, server.Config); !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("shutdown timeout was hidden: %v", err)
	}
}
