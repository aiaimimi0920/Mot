package main

import (
	"encoding/base64"
	"flag"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/discovery"
)

func desktopTestOptions(t *testing.T, args ...string) (*flag.FlagSet, desktopOptions) {
	t.Helper()
	flags := flag.NewFlagSet("desktop-test", flag.ContinueOnError)
	flags.SetOutput(io.Discard)
	root, err := os.Getwd()
	if err != nil {
		t.Fatal(err)
	}
	opts := desktopOptions{
		originAddr:    flags.String("origin-addr", "127.0.0.1:19210", ""),
		coreAddr:      flags.String("core-addr", "127.0.0.1:19220", ""),
		consentAddr:   flags.String("consent-addr", "127.0.0.1:19230", ""),
		ledgerPath:    flags.String("ledger", "", ""),
		runtimeFile:   flags.String("runtime-file", filepath.Join(root, ".desktop-test.runtime.json"), ""),
		originToken:   flags.String("origin-token", "", ""),
		coreTokens:    flags.String("core-tokens", "", ""),
		openDashboard: flags.Bool("open-dashboard", false, ""),
	}
	flags.Bool("auto-approve-scope", false, "")
	flags.Bool("no-runtime-file", false, "")
	flags.Bool("tls-self-signed", false, "")
	flags.String("consent-token", "", "")
	if err := flags.Parse(args); err != nil {
		t.Fatal(err)
	}
	return flags, opts
}

func TestDesktopDefaultsAndIndependentCredentials(t *testing.T) {
	flags, opts := desktopTestOptions(t)
	if err := configureDesktop(flags, opts); err != nil {
		t.Fatal(err)
	}
	for _, addr := range []string{*opts.originAddr, *opts.coreAddr, *opts.consentAddr} {
		if addr != "127.0.0.1:0" {
			t.Fatalf("non-dynamic default address: %s", addr)
		}
	}
	if !*opts.openDashboard || filepath.Dir(*opts.ledgerPath) != filepath.Dir(*opts.runtimeFile) {
		t.Fatal("desktop dashboard or persistence defaults were not applied")
	}
	core := strings.SplitN(*opts.coreTokens, "=", 2)
	if len(core) != 2 || core[1] != desktopCoreID || core[0] == *opts.originToken {
		t.Fatal("desktop identities are not independently authenticated")
	}
	for _, token := range []string{*opts.originToken, core[0]} {
		raw, err := base64.RawURLEncoding.DecodeString(token)
		if err != nil || len(raw) != 32 {
			t.Fatal("desktop credentials must contain exactly 256 random bits")
		}
	}
	other, _, err := desktopTokens()
	if err != nil || other == *opts.originToken {
		t.Fatal("desktop credentials were reused")
	}
}

func TestDesktopExplicitSettingsAndRuntimeEnvironment(t *testing.T) {
	flags, opts := desktopTestOptions(t, "-origin-addr=127.0.0.1:20000", "-open-dashboard=false")
	t.Setenv("G2A_HUB_RUNTIME_FILE", *opts.runtimeFile)
	if discovery.DefaultRuntimeFilePath() != *opts.runtimeFile {
		t.Fatal("runtime environment override was ignored")
	}
	if err := configureDesktop(flags, opts); err != nil {
		t.Fatal(err)
	}
	if *opts.originAddr != "127.0.0.1:20000" || *opts.openDashboard {
		t.Fatal("explicit desktop settings were overwritten")
	}
}

func TestDesktopRejectsUnsafeOverrides(t *testing.T) {
	for _, args := range [][]string{
		{"-origin-token=secret"}, {"-core-tokens=secret=other"}, {"-consent-token=secret"},
		{"-auto-approve-scope"}, {"-tls-self-signed"}, {"-no-runtime-file"},
		{"-origin-addr=localhost:0"}, {"-core-addr=0.0.0.0:0"}, {"-runtime-file="},
		{"-consent-addr=127.0.0.2:0"}, {"-consent-addr=[::ffff:127.0.0.1]:0"},
		{"-ledger="},
	} {
		t.Run(args[0], func(t *testing.T) {
			flags, opts := desktopTestOptions(t, args...)
			if err := configureDesktop(flags, opts); err == nil {
				t.Fatal("unsafe desktop configuration was accepted")
			}
		})
	}
	flags, opts := desktopTestOptions(t)
	*opts.runtimeFile = filepath.Join(filepath.Dir(*opts.runtimeFile), "hub.ledger.json")
	if err := configureDesktop(flags, opts); err == nil {
		t.Fatal("overlapping ledger and runtime paths were accepted")
	}
}

func TestDesktopHealthPIDAndStdinStop(t *testing.T) {
	handler := withDesktopPID(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.WriteHeader(http.StatusOK)
	}))
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, httptest.NewRequest(http.MethodGet, "/g2a/v1/health", nil))
	if response.Header().Get("X-G2A-Hub-PID") != strconv.Itoa(os.Getpid()) {
		t.Fatal("health response omitted the owning process identity")
	}
	select {
	case <-watchStdinStop(strings.NewReader("ignored\nstop\n")):
	case <-time.After(time.Second):
		t.Fatal("explicit stdin stop was ignored")
	}
	select {
	case <-watchStdinStop(strings.NewReader("")):
		t.Fatal("stdin EOF must not shut down a desktop Hub")
	case <-time.After(10 * time.Millisecond):
	}
}
