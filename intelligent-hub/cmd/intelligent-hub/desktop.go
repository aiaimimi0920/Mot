package main

import (
	"bufio"
	"crypto/rand"
	"encoding/base64"
	"flag"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
)

const desktopCoreID = "g2a-desktop-agent"

type desktopOptions struct {
	originAddr, coreAddr, consentAddr *string
	ledgerPath, runtimeFile           *string
	originToken, coreTokens           *string
	openDashboard                     *bool
}

func configureDesktop(flags *flag.FlagSet, opts desktopOptions) error {
	explicit := make(map[string]bool)
	flags.Visit(func(f *flag.Flag) { explicit[f.Name] = true })
	for _, name := range []string{
		"origin-token", "core-tokens", "consent-token", "auto-approve-scope",
		"tls-cert", "tls-key", "tls-self-signed", "outbound-relay", "no-runtime-file",
	} {
		if explicit[name] {
			return fmt.Errorf("desktop mode does not accept -%s", name)
		}
	}
	for name, value := range map[string]*string{
		"origin-addr": opts.originAddr, "core-addr": opts.coreAddr, "consent-addr": opts.consentAddr,
	} {
		if !explicit[name] {
			*value = "127.0.0.1:0"
		}
		host, _, err := net.SplitHostPort(*value)
		ip := net.ParseIP(host)
		if err != nil || ip == nil || !ip.IsLoopback() {
			return fmt.Errorf("desktop %s requires a literal loopback IP address", name)
		}
		if name == "consent-addr" && host != "127.0.0.1" && host != "::1" {
			return fmt.Errorf("desktop consent-addr requires 127.0.0.1 or ::1 for dashboard Host protection")
		}
	}
	if strings.TrimSpace(*opts.runtimeFile) == "" {
		return fmt.Errorf("desktop mode requires a runtime-file")
	}
	if !explicit["ledger"] {
		*opts.ledgerPath = filepath.Join(filepath.Dir(*opts.runtimeFile), "hub.ledger.json")
	}
	ledgerAbsolute, err := filepath.Abs(*opts.ledgerPath)
	if err != nil {
		return err
	}
	runtimeAbsolute, err := filepath.Abs(*opts.runtimeFile)
	if err != nil {
		return err
	}
	samePath := func(a, b string) bool {
		if runtime.GOOS == "windows" {
			return strings.EqualFold(a, b)
		}
		return a == b
	}
	if strings.TrimSpace(*opts.ledgerPath) == "" ||
		!samePath(filepath.Dir(ledgerAbsolute), filepath.Dir(runtimeAbsolute)) {
		return fmt.Errorf("desktop ledger must be in the runtime-file directory")
	}
	for _, reserved := range []string{runtimeAbsolute, runtimeAbsolute + ".pairing.json", runtimeAbsolute + ".lock"} {
		if samePath(ledgerAbsolute, reserved) || samePath(ledgerAbsolute+".lock", reserved) ||
			samePath(ledgerAbsolute+".tmp", reserved) {
			return fmt.Errorf("desktop ledger must not overwrite a runtime discovery file")
		}
	}
	if info, err := os.Lstat(ledgerAbsolute); err == nil && !info.Mode().IsRegular() {
		return fmt.Errorf("desktop ledger must be a regular file")
	} else if err != nil && !os.IsNotExist(err) {
		return err
	}
	*opts.ledgerPath = ledgerAbsolute
	if !explicit["open-dashboard"] {
		*opts.openDashboard = true
	}
	originToken, coreToken, err := desktopTokens()
	if err != nil {
		return err
	}
	*opts.originToken = originToken
	*opts.coreTokens = coreToken + "=" + desktopCoreID
	return nil
}

func desktopTokens() (string, string, error) {
	var tokens [2]string
	for i := range tokens {
		var raw [32]byte
		if _, err := rand.Read(raw[:]); err != nil {
			return "", "", fmt.Errorf("generate desktop credentials: %w", err)
		}
		tokens[i] = base64.RawURLEncoding.EncodeToString(raw[:])
	}
	if tokens[0] == tokens[1] {
		return "", "", fmt.Errorf("desktop credential collision")
	}
	return tokens[0], tokens[1], nil
}

func withDesktopPID(next http.Handler) http.Handler {
	pid := strconv.Itoa(os.Getpid())
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/g2a/v1/health" {
			w.Header().Set("X-G2A-Hub-PID", pid)
		}
		next.ServeHTTP(w, r)
	})
}

// EOF intentionally does not stop a desktop Hub: only an explicit stop line does.
func watchStdinStop(input io.Reader) <-chan struct{} {
	stop := make(chan struct{})
	go func() {
		scanner := bufio.NewScanner(input)
		for scanner.Scan() {
			if strings.TrimSpace(scanner.Text()) == "stop" {
				close(stop)
				return
			}
		}
	}()
	return stop
}
