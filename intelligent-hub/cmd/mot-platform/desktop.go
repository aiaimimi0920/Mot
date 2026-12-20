package main

import (
	"encoding/hex"
	"encoding/json"
	"errors"
	"net"
	"net/http"
	"os"
	"strconv"
	"strings"
	"time"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/platform"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/providerbridge"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/server"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func privateURL(url string) bool {
	port, ok := strings.CutPrefix(url, "http://127.0.0.1:")
	n, err := strconv.ParseUint(port, 10, 16)
	return ok && err == nil && n != 0 && strconv.FormatUint(n, 10) == port
}

func take(key string) string {
	value := os.Getenv(key)
	os.Unsetenv(key)
	return value
}

func runDesktop(mode, db string) error {
	if mode != "setup" && mode != "session" {
		return errors.New("invalid desktop mode")
	}
	const addr = "127.0.0.1:0"
	accounts, err := platform.OpenStore(db, 50)
	if err != nil {
		return err
	}
	ui, err := net.Listen("tcp4", addr)
	if err != nil {
		return err
	}
	defer ui.Close()
	uiAddr := ui.Addr().String()
	ports := map[string]string{"ui_addr": uiAddr}
	serve := make(chan error, 2)
	start := func(ln net.Listener, handler http.Handler) {
		srv := &http.Server{Handler: handler, ReadHeaderTimeout: 5 * time.Second, IdleTimeout: time.Minute}
		go func() { serve <- srv.Serve(ln) }()
	}
	var gw *platform.Gateway
	if mode == "setup" {
		if err := accounts.StartDesktopSession(nil); err != nil {
			return err
		}
		gw = platform.NewGateway(nil, nil, accounts, "", "", "")
	} else {
		operator := take("MOT_PLATFORM_OPERATOR_USER_ID")
		originKey, providerKey := take("MOT_SESSION_ORIGIN_TOKEN"), take("MOT_SESSION_PROVIDER_KEY")
		providerURL := take("MOT_SESSION_PROVIDER_URL")
		admin := os.Getenv("MOT_VOICE_ADMIN_TOKEN")
		if operator == "" || !privateURL(providerURL) || !privateURL(os.Getenv("MOT_VOICE_DAEMON_URL")) ||
			originKey == providerKey || admin == originKey || admin == providerKey {
			return errors.New("invalid desktop session")
		}
		for _, key := range []string{admin, originKey, providerKey} {
			if b, err := hex.DecodeString(key); err != nil || len(b) != 32 {
				return errors.New("invalid desktop credential")
			}
		}
		origin, err := net.Listen("tcp4", addr)
		if err != nil {
			return err
		}
		defer origin.Close()
		ports["origin_addr"] = origin.Addr().String()
		persistence, err := store.NewPersistencePort("")
		if err != nil {
			return err
		}
		defer persistence.Close()
		cfg := hub.DefaultConfig()
		cfg.OriginSharedToken = originKey
		engine := hub.NewEngine(cfg, persistence, nil, nil, nil)
		auth := server.AuthRegistry{OriginToken: originKey, OriginAddr: ports["origin_addr"], CoreTokens: map[string]string{}}
		// Core is in-process only. Never expose a third socket or a discovery file.
		bridge := providerbridge.NewManager(engine, server.NewCoreHandler(engine, auth))
		defer bridge.Close()
		gw = platform.NewGateway(engine, bridge, accounts, ports["origin_addr"], "", "")
		os.Unsetenv("MOT_VOICE_ADMIN_TOKEN")
		if err := gw.ConfigureOperator(operator); err != nil {
			return err
		}
		info, err := bridge.ProbeProvider(providerURL, providerKey, false)
		if err != nil || info.ProviderID != "mot-local" {
			return errors.New("desktop provider unavailable or unexpected identity")
		}
		if err := accounts.StartDesktopSession(&platform.RegisteredProvider{
			ProviderID: info.ProviderID, Name: info.ProviderName, BaseURL: providerURL,
			APIKey: providerKey, Online: true, PlannerMode: info.PlannerMode,
			BaseCreditsPerCall: info.Pricing.BaseCreditsPerCall, CreditsPer1KTokens: info.Pricing.CreditsPer1KTokens,
			AIConfigured: info.AIConfigured, AIModel: info.AIModel, CreatedMs: time.Now().UnixMilli(),
		}); err != nil {
			return err
		}
		if err := gw.RecoverDesktopCharges(); err != nil {
			return err
		}
		stop := make(chan struct{})
		defer close(stop)
		engine.StartBackgroundLeaseReaper(stop, 2*time.Second)
		gw.StartMeteringWorker(stop)
		start(origin, server.NewOriginHandler(engine, auth))
	}
	start(ui, gw.DesktopHandler(uiAddr))
	if err := json.NewEncoder(os.Stdout).Encode(ports); err != nil {
		return err
	}
	return <-serve
}
