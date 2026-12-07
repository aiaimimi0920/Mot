package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"log"
	"net"
	"net/http"
	"os/exec"
	"runtime"
	"time"
)

func configureServerCancellation(servers ...*http.Server) context.CancelFunc {
	base, cancel := context.WithCancel(context.Background())
	for _, server := range servers {
		server.BaseContext = func(net.Listener) context.Context { return base }
	}
	return cancel
}

func serveReporter(failures chan<- error) func(string, error) {
	return func(name string, err error) {
		if err != nil && !errors.Is(err, http.ErrServerClosed) {
			failures <- fmt.Errorf("serve %s: %w", name, err)
		}
	}
}

func shutdownServers(cancelRequests context.CancelFunc, servers ...*http.Server) error {
	cancelRequests()
	return shutdownServersWithin(3*time.Second, servers...)
}

func shutdownServersWithin(timeout time.Duration, servers ...*http.Server) error {
	ctx, cancel := context.WithTimeout(context.Background(), timeout)
	defer cancel()
	var failures []error
	for _, server := range servers {
		if err := server.Shutdown(ctx); err != nil {
			failures = append(failures, fmt.Errorf("shutdown server: %w", err))
		}
		if err := server.Close(); err != nil {
			failures = append(failures, fmt.Errorf("close server: %w", err))
		}
	}
	return errors.Join(failures...)
}

func verifyDesktopListeners(originAddr, coreAddr, consentAddr string) error {
	client := &http.Client{
		Timeout:   2 * time.Second,
		Transport: &http.Transport{Proxy: nil},
		CheckRedirect: func(_ *http.Request, _ []*http.Request) error {
			return http.ErrUseLastResponse
		},
	}
	defer client.CloseIdleConnections()
	for _, endpoint := range []string{
		"http://" + originAddr + "/g2a/v1/health",
		"http://" + coreAddr + "/g2a/v1/health",
		"http://" + consentAddr + "/",
	} {
		response, err := client.Get(endpoint)
		if err != nil {
			return fmt.Errorf("desktop listener readiness: %w", err)
		}
		_, _ = io.Copy(io.Discard, io.LimitReader(response.Body, 65536))
		_ = response.Body.Close()
		if response.StatusCode != http.StatusOK {
			return fmt.Errorf("desktop listener readiness returned HTTP %d", response.StatusCode)
		}
	}
	return nil
}

func openBrowser(url string) {
	var command *exec.Cmd
	switch runtime.GOOS {
	case "windows":
		command = exec.Command("rundll32", "url.dll,FileProtocolHandler", url)
	case "darwin":
		command = exec.Command("open", url)
	default:
		command = exec.Command("xdg-open", url)
	}
	if err := command.Start(); err != nil {
		log.Printf("open dashboard: %v", err)
		return
	}
	go func() { _ = command.Wait() }()
}
