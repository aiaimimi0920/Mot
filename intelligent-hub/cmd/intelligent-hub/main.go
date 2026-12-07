package main

import (
	"context"
	"crypto/tls"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"log"
	"net"
	"net/http"
	"os"
	"os/signal"
	"strings"
	"syscall"
	"time"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/discovery"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/relay"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/server"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/transportpolicy"
)

func main() {
	if err := run(); err != nil {
		log.Print(err)
		os.Exit(1)
	}
}

func run() (runErr error) {
	desktop := flag.Bool("desktop", len(os.Args) == 1, "Run secure local desktop Hub with private automatic pairing")
	stdinControl := flag.Bool("stdin-control", false, "Accept an explicit stop line on stdin for graceful shutdown")
	originAddr := flag.String("origin-addr", "127.0.0.1:19210", "Origin Interface listen address")
	coreAddr := flag.String("core-addr", "127.0.0.1:19220", "Core Interface listen address")
	consentAddr := flag.String("consent-addr", "127.0.0.1:19230", "Trusted Player Dashboard & Consent listen address (loopback only)")
	ledgerPath := flag.String("ledger", "", "Optional durable JSON ledger file path")
	autoScope := flag.Bool("auto-approve-scope", false, "Automatically approve narrowed session scopes (for local pairing/testing)")
	originToken := flag.String("origin-token", "", "Shared Bearer token for Origin <-> Hub calls")
	coreTokensRaw := flag.String("core-tokens", "", "Comma-separated token=core_id mappings (empty allows bearer=<core_id> in local dev)")
	consentToken := flag.String("consent-token", "", "Bearer token protecting Trusted Player Consent port")
	tlsCert := flag.String("tls-cert", "", "Optional TLS 1.3 certificate file for Core Interface")
	tlsKey := flag.String("tls-key", "", "Optional TLS 1.3 private key file for Core Interface")
	tlsSelfSigned := flag.Bool("tls-self-signed", false, "Generate ephemeral in-memory ECDSA P-256 TLS 1.3 certificate for Core Interface")
	rateLimit := flag.Int("rate-limit-per-sec", 240, "Max requests per second per session before 429 resource_limit")
	runtimeFile := flag.String("runtime-file", discovery.DefaultRuntimeFilePath(), "Local Hub discovery manifest path (set empty to disable)")
	noRuntimeFile := flag.Bool("no-runtime-file", false, "Disable writing local Hub discovery manifest")
	openDashboard := flag.Bool("open-dashboard", false, "Open Trusted Player Security Dashboard in default browser on startup")
	outboundRelay := flag.String("outbound-relay", "", "Optional Cloud Relay URL for NAT-traversal outbound tunnel (zero inbound router ports)")
	hubRelayID := flag.String("hub-id", "hub-local", "Hub identifier presented to Cloud Relay when -outbound-relay is set")
	relayToken := flag.String("relay-token", "", "Bearer token authenticating this Hub to -outbound-relay")
	printPortsJSON := flag.Bool("print-ports-json", false, "Print bound addresses as single-line JSON on startup")
	flag.Parse()

	var desktopRuntime *discovery.DesktopRuntime
	if *desktop {
		if err := configureDesktop(flag.CommandLine, desktopOptions{
			originAddr: originAddr, coreAddr: coreAddr, consentAddr: consentAddr,
			ledgerPath: ledgerPath, runtimeFile: runtimeFile, originToken: originToken,
			coreTokens: coreTokensRaw, openDashboard: openDashboard,
		}); err != nil {
			return err
		}
		var err error
		desktopRuntime, err = discovery.AcquireDesktopRuntime(*runtimeFile)
		if err != nil {
			return err
		}
		defer desktopRuntime.Close()
		*runtimeFile = desktopRuntime.Path
		*ledgerPath, err = desktopRuntime.LockLedger(*ledgerPath)
		if err != nil {
			return err
		}
	}

	persistence, err := store.NewPersistencePort(*ledgerPath)
	if err != nil {
		return fmt.Errorf("init persistence: %w", err)
	}
	defer func() {
		if err := persistence.Close(); err != nil {
			runErr = errors.Join(runErr, fmt.Errorf("close persistence: %w", err))
		}
	}()

	cfg := hub.DefaultConfig()
	cfg.AutoApproveScope = *autoScope
	cfg.OriginSharedToken = *originToken
	cfg.RateLimitPerWindow = *rateLimit
	engine := hub.NewEngine(cfg, persistence, nil, nil, nil)

	stopReaper := make(chan struct{})
	defer close(stopReaper)
	engine.StartBackgroundLeaseReaper(stopReaper, 2*time.Second)

	coreMap := make(map[string]string)
	if *coreTokensRaw != "" {
		for _, pair := range strings.Split(*coreTokensRaw, ",") {
			kv := strings.SplitN(strings.TrimSpace(pair), "=", 2)
			if len(kv) == 2 && strings.TrimSpace(kv[0]) != "" && strings.TrimSpace(kv[1]) != "" {
				coreMap[kv[0]] = kv[1]
			} else {
				return fmt.Errorf("core-tokens requires non-empty token=core_id mappings")
			}
		}
	}
	if (*tlsCert == "") != (*tlsKey == "") {
		return fmt.Errorf("tls-cert and tls-key must be supplied together")
	}
	useTLS := (*tlsCert != "" && *tlsKey != "") || *tlsSelfSigned
	for name, addr := range map[string]string{"origin": *originAddr, "consent": *consentAddr} {
		host, _, err := net.SplitHostPort(addr)
		if err != nil || !transportpolicy.IsLoopbackHost(host) {
			return fmt.Errorf("%s interface must bind a loopback address", name)
		}
	}
	coreHost, _, err := net.SplitHostPort(*coreAddr)
	if err != nil {
		return fmt.Errorf("invalid core-addr: %w", err)
	}
	if !transportpolicy.IsLoopbackHost(coreHost) && (!useTLS || len(coreMap) == 0) {
		return fmt.Errorf("non-loopback Core listener requires TLS 1.3 and explicit core-tokens")
	}
	if *outboundRelay != "" {
		if err := transportpolicy.ValidateEndpoint(*outboundRelay, *relayToken); err != nil {
			return fmt.Errorf("invalid outbound relay: %w", err)
		}
		if len(coreMap) == 0 {
			return fmt.Errorf("outbound relay requires explicit core-tokens")
		}
	}

	originLn, err := net.Listen("tcp", *originAddr)
	if err != nil {
		return fmt.Errorf("listen origin %s: %w", *originAddr, err)
	}
	defer originLn.Close()
	coreLn, err := net.Listen("tcp", *coreAddr)
	if err != nil {
		return fmt.Errorf("listen core %s: %w", *coreAddr, err)
	}
	defer coreLn.Close()
	consentLn, err := net.Listen("tcp", *consentAddr)
	if err != nil {
		return fmt.Errorf("listen consent %s: %w", *consentAddr, err)
	}
	defer consentLn.Close()

	auth := server.AuthRegistry{
		OriginToken:  *originToken,
		CoreTokens:   coreMap,
		ConsentToken: *consentToken,
		OriginAddr:   originLn.Addr().String(),
		CoreAddr:     coreLn.Addr().String(),
	}

	var ephemeralCertPEM []byte
	tlsConfig := &tls.Config{MinVersion: tls.VersionTLS13}
	if *tlsSelfSigned {
		genCert, pemBytes, err := discovery.GenerateEphemeralTLS13Cert()
		if err != nil {
			return fmt.Errorf("generate self-signed TLS 1.3 cert: %w", err)
		}
		tlsConfig.Certificates = []tls.Certificate{genCert}
		ephemeralCertPEM = pemBytes
	}

	coreHandler := server.NewCoreHandler(engine, auth)
	originSrv := &http.Server{
		Handler:           server.NewOriginHandler(engine, auth),
		ReadHeaderTimeout: 5 * time.Second,
		IdleTimeout:       90 * time.Second,
		MaxHeaderBytes:    64 << 10,
	}
	coreSrv := &http.Server{
		Handler:           coreHandler,
		TLSConfig:         tlsConfig,
		ReadHeaderTimeout: 5 * time.Second,
		IdleTimeout:       90 * time.Second,
		MaxHeaderBytes:    64 << 10,
	}
	consentSrv := &http.Server{
		Handler:           server.NewTrustedConsentHandler(engine, auth),
		ReadHeaderTimeout: 5 * time.Second,
		IdleTimeout:       90 * time.Second,
		MaxHeaderBytes:    64 << 10,
	}
	if *desktop {
		originSrv.Handler = withDesktopPID(originSrv.Handler)
		coreSrv.Handler = withDesktopPID(coreSrv.Handler)
	}
	cancelServers := configureServerCancellation(originSrv, coreSrv, consentSrv)
	defer func() {
		runErr = errors.Join(runErr, shutdownServers(cancelServers, originSrv, coreSrv, consentSrv))
	}()
	sigCh := make(chan os.Signal, 1)
	signal.Notify(sigCh, syscall.SIGINT, syscall.SIGTERM)
	defer signal.Stop(sigCh)
	serveErrors := make(chan error, 3)
	reportServe := serveReporter(serveErrors)
	go func() { reportServe("origin", originSrv.Serve(originLn)) }()
	go func() {
		if *tlsCert != "" && *tlsKey != "" {
			reportServe("core", coreSrv.ServeTLS(coreLn, *tlsCert, *tlsKey))
		} else if *tlsSelfSigned {
			tlsLn := tls.NewListener(coreLn, tlsConfig)
			reportServe("core", coreSrv.Serve(tlsLn))
		} else {
			reportServe("core", coreSrv.Serve(coreLn))
		}
	}()
	go func() { reportServe("consent", consentSrv.Serve(consentLn)) }()

	tunnelCtx, cancelTunnel := context.WithCancel(context.Background())
	defer cancelTunnel()
	if *outboundRelay != "" {
		tunnel := relay.NewOutboundCloudTunnel(*outboundRelay, *hubRelayID, *relayToken, coreHandler, engine)
		if err := tunnel.Start(tunnelCtx); err != nil {
			return fmt.Errorf("start outbound relay: %w", err)
		}
	}

	manifestPath := *runtimeFile
	if *noRuntimeFile {
		manifestPath = ""
	}
	if desktopRuntime != nil {
		if err := verifyDesktopListeners(originLn.Addr().String(), coreLn.Addr().String(),
			consentLn.Addr().String()); err != nil {
			return err
		}
		coreToken := strings.SplitN(*coreTokensRaw, "=", 2)[0]
		if err := desktopRuntime.Write(originLn.Addr().String(), coreLn.Addr().String(),
			consentLn.Addr().String(), *originToken, coreToken); err != nil {
			return fmt.Errorf("write desktop discovery: %w", err)
		}
	} else if manifestPath != "" {
		if err := discovery.WriteRuntimeManifest(
			manifestPath,
			originLn.Addr().String(),
			coreLn.Addr().String(),
			consentLn.Addr().String(),
			useTLS,
		); err != nil {
			log.Printf("write runtime manifest: %v", err)
		}
		defer discovery.RemoveRuntimeManifestIfOwned(manifestPath)
	}

	coreScheme := "http"
	if useTLS {
		coreScheme = "https"
	}
	info := map[string]string{
		"g2a_version":   "0.0.1",
		"origin_addr":   originLn.Addr().String(),
		"core_addr":     coreLn.Addr().String(),
		"core_url":      coreScheme + "://" + coreLn.Addr().String(),
		"consent_addr":  consentLn.Addr().String(),
		"dashboard_url": "http://" + consentLn.Addr().String() + "/",
		"runtime_file":  manifestPath,
		"ca_cert_pem":   string(ephemeralCertPEM),
	}
	select {
	case err := <-serveErrors:
		return err
	default:
	}
	if *openDashboard {
		openBrowser(info["dashboard_url"])
	}
	if *printPortsJSON {
		raw, _ := json.Marshal(info)
		fmt.Println(string(raw))
	} else {
		log.Printf("G2A Intelligent Hub V0.0.1 ready | Origin=%s | Core=%s | Dashboard=%s",
			info["origin_addr"], info["core_addr"], info["dashboard_url"])
	}

	var stdinStop <-chan struct{}
	if *stdinControl {
		stdinStop = watchStdinStop(os.Stdin)
	}
	select {
	case <-sigCh:
		return nil
	case <-stdinStop:
		return nil
	case err := <-serveErrors:
		return err
	}
}
