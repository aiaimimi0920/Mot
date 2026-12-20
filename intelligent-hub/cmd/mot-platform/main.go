package main

import (
	"context"
	"encoding/json"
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
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/platform"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/providerbridge"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/server"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func main() {
	if err := run(); err != nil {
		fmt.Fprintf(os.Stderr, "mot-platform: %v\n", err)
		os.Exit(1)
	}
}

func run() error {
	originAddr := flag.String("origin-addr", "127.0.0.1:19210", "Origin Interface listen address (for game engine plugins)")
	coreAddr := flag.String("core-addr", "127.0.0.1:19220", "Core Interface listen address")
	uiAddr := flag.String("ui-addr", "127.0.0.1:19300", "Commercial Aggregation Platform Web UI & API listen address")
	originToken := flag.String("origin-token", "", "Optional Origin shared Bearer token")
	ledgerPath := flag.String("ledger", "", "Optional durable Hub JSON ledger file path")
	platformDB := flag.String("platform-db", ".mot-platform/platform-state.json", "Commercial platform accounts & billing store path")
	initialCredits := flag.Int64("initial-credits", 50, "Initial trial credits granted upon new user registration")
	defaultProviderURL := flag.String("default-provider-url", "", "Optional default Companion Service-Provider URL to pre-register")
	defaultProviderKey := flag.String("default-provider-key", "", "Optional API key for default Companion Service Provider")
	allowInsecure := flag.Bool("allow-insecure-http", false, "Allow plain HTTP for default non-loopback LAN provider")
	hubID := flag.String("hub-id", "mot-commercial-gateway", "Gateway identifier presented on bidirectional relay")
	noRuntimeFile := flag.Bool("no-runtime-file", false, "Disable writing local Hub discovery manifest")
	runtimeFile := flag.String("runtime-file", discovery.DefaultRuntimeFilePath(), "Hub discovery manifest path")
	printJSON := flag.Bool("print-ports-json", false, "Print bound addresses as JSON line on startup")
	desktop := flag.String("desktop", "", "Private companion launcher mode: setup or session")
	flag.Parse()
	if *desktop != "" {
		return runDesktop(*desktop, *platformDB)
	}

	persistence, err := store.NewPersistencePort(*ledgerPath)
	if err != nil {
		return err
	}
	defer persistence.Close()

	platStore, err := platform.OpenStore(*platformDB, *initialCredits)
	if err != nil {
		return err
	}

	cfg := hub.DefaultConfig()
	cfg.OriginSharedToken = *originToken
	engine := hub.NewEngine(cfg, persistence, nil, nil, nil)

	originLn, err := net.Listen("tcp", *originAddr)
	if err != nil {
		return fmt.Errorf("listen origin: %w", err)
	}
	coreLn, err := net.Listen("tcp", *coreAddr)
	if err != nil {
		_ = originLn.Close()
		return fmt.Errorf("listen core: %w", err)
	}
	uiLn, err := net.Listen("tcp", *uiAddr)
	if err != nil {
		_ = originLn.Close()
		_ = coreLn.Close()
		return fmt.Errorf("listen platform ui: %w", err)
	}

	auth := server.AuthRegistry{
		OriginToken: *originToken,
		CoreTokens:  map[string]string{},
		OriginAddr:  originLn.Addr().String(),
		CoreAddr:    coreLn.Addr().String(),
	}
	originHandler := server.NewOriginHandler(engine, auth)
	coreHandler := server.NewCoreHandler(engine, auth)
	bridge := providerbridge.NewManager(engine, coreHandler)
	defer bridge.Close()
	defer originLn.Close()
	defer coreLn.Close()
	defer uiLn.Close()

	gw := platform.NewGateway(engine, bridge, platStore, originLn.Addr().String(), coreLn.Addr().String(), *hubID)
	if err := gw.ConfigureOperator(os.Getenv("MOT_PLATFORM_OPERATOR_USER_ID")); err != nil {
		return err
	}
	if err := gw.ConfigureCreditIssuer(os.Getenv("MOT_CREDIT_ISSUER_PUBLIC_KEY")); err != nil {
		return err
	}

	if strings.TrimSpace(*defaultProviderURL) != "" {
		info, probeErr := bridge.ProbeProvider(*defaultProviderURL, *defaultProviderKey, *allowInsecure)
		pid := "mot-rust-provider"
		pname := "Mot Rust Companion Provider"
		baseRate := int64(2)
		tokRate := int64(5)
		planner := "auto"
		if probeErr == nil {
			if info.ProviderID != "" {
				pid = info.ProviderID
			}
			if info.ProviderName != "" {
				pname = info.ProviderName
			}
			baseRate = info.Pricing.BaseCreditsPerCall
			tokRate = info.Pricing.CreditsPer1KTokens
			planner = info.PlannerMode
		}
		_, err := platStore.UpsertProvider(platform.RegisteredProvider{
			ProviderID:         pid,
			Name:               pname,
			BaseURL:            strings.TrimRight(strings.TrimSpace(*defaultProviderURL), "/"),
			APIKey:             *defaultProviderKey,
			AllowInsecureHTTP:  *allowInsecure,
			PlannerMode:        planner,
			BaseCreditsPerCall: baseRate,
			CreditsPer1KTokens: tokRate,
			AIConfigured:       probeErr == nil && info.AIConfigured,
			AIModel:            info.AIModel,
			Online:             probeErr == nil,
		})
		if err != nil {
			return fmt.Errorf("save default provider: %w", err)
		}
	}

	if !*noRuntimeFile && *runtimeFile != "" {
		_ = discovery.WriteRuntimeManifest(*runtimeFile, originLn.Addr().String(), coreLn.Addr().String(), uiLn.Addr().String(), false)
		defer discovery.RemoveRuntimeManifestIfOwned(*runtimeFile)
	}

	stopCh := make(chan struct{})
	defer close(stopCh)
	engine.StartBackgroundLeaseReaper(stopCh, 2*time.Second)

	gw.StartMeteringWorker(stopCh)

	originSrv := &http.Server{Handler: originHandler}
	coreSrv := &http.Server{Handler: coreHandler}
	uiSrv := &http.Server{Handler: gw.Handler()}

	go func() { _ = originSrv.Serve(originLn) }()
	go func() { _ = coreSrv.Serve(coreLn) }()
	go func() { _ = uiSrv.Serve(uiLn) }()

	if *printJSON {
		line, _ := json.Marshal(map[string]string{
			"origin_addr": originLn.Addr().String(),
			"core_addr":   coreLn.Addr().String(),
			"ui_addr":     uiLn.Addr().String(),
		})
		fmt.Println(string(line))
	} else {
		log.Printf("[mot-platform] READY ui=http://%s origin=%s core=%s", uiLn.Addr().String(), originLn.Addr().String(), coreLn.Addr().String())
	}

	sigCh := make(chan os.Signal, 1)
	signal.Notify(sigCh, os.Interrupt, syscall.SIGTERM)
	<-sigCh

	shCtx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	_ = uiSrv.Shutdown(shCtx)
	_ = coreSrv.Shutdown(shCtx)
	_ = originSrv.Shutdown(shCtx)
	return nil
}
