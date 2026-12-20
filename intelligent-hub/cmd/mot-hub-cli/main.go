package main

import (
	"bytes"
	"context"
	"encoding/json"
	"flag"
	"fmt"
	"io"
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
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/providerbridge"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/server"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func main() {
	if len(os.Args) < 2 {
		if err := runServe(os.Args[1:]); err != nil {
			fmt.Fprintf(os.Stderr, "mot-hub-cli: %v\n", err)
			os.Exit(1)
		}
		return
	}
	sub := os.Args[1]
	var err error
	switch sub {
	case "serve":
		err = runServe(os.Args[2:])
	case "status":
		err = runClientGet(os.Args[2:], "/cli/v1/status")
	case "slots":
		err = runClientGet(os.Args[2:], "/cli/v1/slots")
	case "attach":
		err = runClientAttach(os.Args[2:])
	case "detach":
		err = runClientDetach(os.Args[2:])
	case "ask":
		err = runClientAsk(os.Args[2:])
	case "-h", "--help", "help":
		printUsage()
		return
	default:
		if strings.HasPrefix(sub, "-") {
			err = runServe(os.Args[1:])
		} else {
			printUsage()
			err = fmt.Errorf("unknown subcommand %q", sub)
		}
	}
	if err != nil {
		fmt.Fprintf(os.Stderr, "mot-hub-cli: %v\n", err)
		os.Exit(1)
	}
}

func printUsage() {
	fmt.Println(`mot-hub-cli — 本地游戏信息汇总终端 (Local Game Info Summary CLI, G2A V0.0.1)

Commands:
  serve   启动本地游戏信息汇总终端守护进程（接收引擎插件信息并与服务商伴玩智能体双向通信）
  status  查看本地汇总终端状态与已连接伴玩会话
  slots   查看所有已接入游戏的标准化状态快照与能力汇总
  attach  将本地游戏槽位双向绑定到指定的服务商伴玩智能体端点
  ask     向已绑定的服务商伴玩智能体发送伴玩指令并执行双向动作/对话回调
  detach  断开游戏槽位与伴玩服务端点的会话`)
}

func runServe(args []string) error {
	fs := flag.NewFlagSet("serve", flag.ContinueOnError)
	originAddr := fs.String("origin-addr", "127.0.0.1:19210", "Origin Interface listen address (for game engine plugins)")
	coreAddr := fs.String("core-addr", "127.0.0.1:19220", "Core Interface listen address")
	cliAddr := fs.String("cli-addr", "127.0.0.1:19240", "Local CLI control listen address")
	originToken := fs.String("origin-token", "", "Optional Origin shared Bearer token")
	ledgerPath := fs.String("ledger", "", "Optional durable JSON ledger path")
	providerURL := fs.String("provider-url", "", "Optional Companion Service-Provider URL to auto-attach incoming game slots")
	providerKey := fs.String("provider-key", "", "Optional Bearer API key for Companion Service Provider")
	providerID := fs.String("provider-id", "mot-rust-provider", "Companion Provider Core ID")
	hubID := fs.String("hub-id", "hub-cli-local", "Hub identifier presented on bidirectional relay")
	plannerMode := fs.String("planner", "", "Optional planner mode hint (auto|llm|rules)")
	allowInsecure := fs.Bool("allow-insecure-http", false, "Allow plain HTTP for non-loopback LAN provider testing")
	noRuntimeFile := fs.Bool("no-runtime-file", false, "Disable writing local Hub discovery manifest")
	runtimeFile := fs.String("runtime-file", discovery.DefaultRuntimeFilePath(), "Hub discovery manifest path")
	printJSON := fs.Bool("print-ports-json", false, "Print bound addresses as JSON line on startup")
	if err := fs.Parse(args); err != nil {
		return err
	}

	persistence, err := store.NewPersistencePort(*ledgerPath)
	if err != nil {
		return err
	}
	defer persistence.Close()

	cfg := hub.DefaultConfig()
	cfg.AutoApproveScope = true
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
	cliLn, err := net.Listen("tcp", *cliAddr)
	if err != nil {
		_ = originLn.Close()
		_ = coreLn.Close()
		return fmt.Errorf("listen cli: %w", err)
	}

	auth := server.AuthRegistry{
		OriginToken: *originToken,
		CoreTokens:  map[string]string{}, // empty allows bearer=<core_id> in dev/bridge
		OriginAddr:  originLn.Addr().String(),
		CoreAddr:    coreLn.Addr().String(),
	}
	originHandler := server.NewOriginHandler(engine, auth)
	coreHandler := server.NewCoreHandler(engine, auth)
	bridge := providerbridge.NewManager(engine, coreHandler)
	defer bridge.Close()

	if !*noRuntimeFile && *runtimeFile != "" {
		_ = discovery.WriteRuntimeManifest(*runtimeFile, originLn.Addr().String(), coreLn.Addr().String(), cliLn.Addr().String(), false)
		defer discovery.RemoveRuntimeManifestIfOwned(*runtimeFile)
	}

	stopCh := make(chan struct{})
	defer close(stopCh)
	engine.StartBackgroundLeaseReaper(stopCh, 2*time.Second)

	// Auto-attach incoming game slots when --provider-url is specified
	if strings.TrimSpace(*providerURL) != "" {
		lifecycleWake, unsubLifecycle := engine.SubscribeLifecycleWake()
		activityWake, unsubActivity := bridge.SubscribeActivityWake()
		go func() {
			defer unsubLifecycle()
			defer unsubActivity()
			ticker := time.NewTicker(1200 * time.Millisecond)
			defer ticker.Stop()
			for {
				select {
				case <-stopCh:
					return
				default:
				}
				for _, sl := range providerbridge.InspectOnlineSlots(engine) {
					if !sl.PlayerOnline {
						continue
					}
					if !bridge.HasLiveBinding(sl.SlotID) {
						b, errAttach := bridge.AttachSlot(providerbridge.AttachRequest{
							OnlyIfMissing:     true,
							SlotID:            sl.SlotID,
							TenantID:          "cli-local",
							ProviderID:        *providerID,
							ProviderURL:       *providerURL,
							ProviderAPIKey:    *providerKey,
							AllowInsecureHTTP: *allowInsecure,
							HubID:             *hubID,
							CoreID:            *providerID,
							CoreToken:         *providerID,
							PlannerMode:       *plannerMode,
						})
						if errAttach == nil {
							log.Printf("[mot-hub-cli] Auto-attached slot %s <-> provider %s (session=%s)", sl.SlotID, b.ProviderURL, b.ProviderSessionID)
						}
					} else if acts, _, errAct := bridge.DrainNewActivities(sl.SlotID); errAct == nil {
						for _, a := range acts {
							log.Printf("[mot-hub-cli] Slot %s bidirectional turn #%d: intent=%q queue=%v tokens=%d", sl.SlotID, a.Seq, a.IntentSummary, a.QueueState, a.Usage.TotalTokens)
						}
					}
				}
				select {
				case <-stopCh:
					return
				case <-lifecycleWake:
				case <-activityWake:
				case <-ticker.C:
				}
			}
		}()
	}

	cliMux := http.NewServeMux()
	cliMux.HandleFunc("/cli/v1/status", func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json; charset=utf-8")
		_ = json.NewEncoder(w).Encode(map[string]any{
			"ok":          true,
			"origin_addr": originLn.Addr().String(),
			"core_addr":   coreLn.Addr().String(),
			"cli_addr":    cliLn.Addr().String(),
			"slots":       providerbridge.InspectStandardizedSlots(engine),
			"bindings":    bridge.ListBindings(),
		})
	})
	cliMux.HandleFunc("/cli/v1/slots", func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json; charset=utf-8")
		_ = json.NewEncoder(w).Encode(map[string]any{
			"ok":    true,
			"slots": providerbridge.InspectStandardizedSlots(engine),
		})
	})
	cliMux.HandleFunc("/cli/v1/attach", func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json; charset=utf-8")
		var req struct {
			SlotID            string `json:"slot_id"`
			ProviderURL       string `json:"provider_url"`
			ProviderAPIKey    string `json:"provider_key"`
			ProviderID        string `json:"provider_id"`
			PlannerMode       string `json:"planner_mode"`
			AllowInsecureHTTP bool   `json:"allow_insecure_http"`
		}
		if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
			w.WriteHeader(http.StatusBadRequest)
			_ = json.NewEncoder(w).Encode(map[string]any{"ok": false, "error": err.Error()})
			return
		}
		pid := req.ProviderID
		if pid == "" {
			pid = *providerID
		}
		pURL := req.ProviderURL
		if pURL == "" {
			pURL = *providerURL
		}
		pKey := req.ProviderAPIKey
		if pKey == "" {
			pKey = *providerKey
		}
		b, errAttach := bridge.AttachSlot(providerbridge.AttachRequest{
			SlotID:            req.SlotID,
			TenantID:          "cli-local",
			ProviderID:        pid,
			ProviderURL:       pURL,
			ProviderAPIKey:    pKey,
			AllowInsecureHTTP: req.AllowInsecureHTTP || *allowInsecure,
			HubID:             *hubID,
			CoreID:            pid,
			CoreToken:         pid,
			PlannerMode:       req.PlannerMode,
		})
		if errAttach != nil {
			w.WriteHeader(http.StatusBadRequest)
			_ = json.NewEncoder(w).Encode(map[string]any{"ok": false, "error": errAttach.Error()})
			return
		}
		_ = json.NewEncoder(w).Encode(map[string]any{"ok": true, "binding": b})
	})
	cliMux.HandleFunc("/cli/v1/detach", func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json; charset=utf-8")
		var req struct {
			SlotID string `json:"slot_id"`
		}
		_ = json.NewDecoder(r.Body).Decode(&req)
		if err := bridge.DetachSlot(req.SlotID); err != nil {
			w.WriteHeader(http.StatusBadRequest)
			_ = json.NewEncoder(w).Encode(map[string]any{"ok": false, "error": err.Error()})
			return
		}
		_ = json.NewEncoder(w).Encode(map[string]any{"ok": true, "slot_id": req.SlotID})
	})
	cliMux.HandleFunc("/cli/v1/ask", func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json; charset=utf-8")
		var req struct {
			SlotID  string `json:"slot_id"`
			Command string `json:"command"`
		}
		if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
			w.WriteHeader(http.StatusBadRequest)
			_ = json.NewEncoder(w).Encode(map[string]any{"ok": false, "error": err.Error()})
			return
		}
		res, errInv := bridge.InvokeSlot(req.SlotID, req.Command, "player_command")
		if errInv != nil {
			w.WriteHeader(http.StatusBadRequest)
			_ = json.NewEncoder(w).Encode(map[string]any{"ok": false, "error": errInv.Error()})
			return
		}
		_ = json.NewEncoder(w).Encode(map[string]any{"ok": true, "result": res})
	})

	originSrv := &http.Server{Handler: originHandler}
	coreSrv := &http.Server{Handler: coreHandler}
	cliSrv := &http.Server{Handler: cliMux}

	go func() { _ = originSrv.Serve(originLn) }()
	go func() { _ = coreSrv.Serve(coreLn) }()
	go func() { _ = cliSrv.Serve(cliLn) }()

	if *printJSON {
		line, _ := json.Marshal(map[string]string{
			"origin_addr": originLn.Addr().String(),
			"core_addr":   coreLn.Addr().String(),
			"cli_addr":    cliLn.Addr().String(),
		})
		fmt.Println(string(line))
	} else {
		log.Printf("[mot-hub-cli] READY origin=%s core=%s cli=%s", originLn.Addr().String(), coreLn.Addr().String(), cliLn.Addr().String())
	}

	sigCh := make(chan os.Signal, 1)
	signal.Notify(sigCh, os.Interrupt, syscall.SIGTERM)
	<-sigCh

	shCtx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	_ = cliSrv.Shutdown(shCtx)
	_ = coreSrv.Shutdown(shCtx)
	_ = originSrv.Shutdown(shCtx)
	return nil
}

func runClientGet(args []string, path string) error {
	fs := flag.NewFlagSet("get", flag.ContinueOnError)
	cliAddr := fs.String("cli-addr", "127.0.0.1:19240", "CLI daemon address")
	if err := fs.Parse(args); err != nil {
		return err
	}
	resp, err := http.Get("http://" + *cliAddr + path)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	raw, _ := io.ReadAll(resp.Body)
	var pretty bytes.Buffer
	if json.Indent(&pretty, raw, "", "  ") == nil {
		fmt.Println(pretty.String())
	} else {
		fmt.Println(string(raw))
	}
	if resp.StatusCode >= 400 {
		return fmt.Errorf("HTTP %d", resp.StatusCode)
	}
	return nil
}

func runClientAttach(args []string) error {
	fs := flag.NewFlagSet("attach", flag.ContinueOnError)
	cliAddr := fs.String("cli-addr", "127.0.0.1:19240", "CLI daemon address")
	slotID := fs.String("slot", "", "Slot ID to bind")
	providerURL := fs.String("provider-url", "", "Companion Service Provider URL")
	providerKey := fs.String("provider-key", "", "Companion Service Provider API key")
	providerID := fs.String("provider-id", "mot-rust-provider", "Provider Core ID")
	planner := fs.String("planner", "", "Planner mode (auto|llm|rules)")
	allowInsecure := fs.Bool("allow-insecure-http", false, "Allow non-loopback HTTP")
	if err := fs.Parse(args); err != nil {
		return err
	}
	return postCLIJSON(*cliAddr, "/cli/v1/attach", map[string]any{
		"slot_id":             *slotID,
		"provider_url":        *providerURL,
		"provider_key":        *providerKey,
		"provider_id":         *providerID,
		"planner_mode":        *planner,
		"allow_insecure_http": *allowInsecure,
	})
}

func runClientDetach(args []string) error {
	fs := flag.NewFlagSet("detach", flag.ContinueOnError)
	cliAddr := fs.String("cli-addr", "127.0.0.1:19240", "CLI daemon address")
	slotID := fs.String("slot", "", "Slot ID to detach")
	if err := fs.Parse(args); err != nil {
		return err
	}
	return postCLIJSON(*cliAddr, "/cli/v1/detach", map[string]any{"slot_id": *slotID})
}

func runClientAsk(args []string) error {
	fs := flag.NewFlagSet("ask", flag.ContinueOnError)
	cliAddr := fs.String("cli-addr", "127.0.0.1:19240", "CLI daemon address")
	slotID := fs.String("slot", "", "Slot ID")
	cmdText := fs.String("command", "", "Player instruction")
	if err := fs.Parse(args); err != nil {
		return err
	}
	text := strings.TrimSpace(*cmdText)
	if text == "" && fs.NArg() > 0 {
		text = strings.Join(fs.Args(), " ")
	}
	return postCLIJSON(*cliAddr, "/cli/v1/ask", map[string]any{
		"slot_id": *slotID,
		"command": text,
	})
}

func postCLIJSON(cliAddr, path string, payload any) error {
	raw, _ := json.Marshal(payload)
	resp, err := http.Post("http://"+cliAddr+path, "application/json", bytes.NewReader(raw))
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	out, _ := io.ReadAll(resp.Body)
	var pretty bytes.Buffer
	if json.Indent(&pretty, out, "", "  ") == nil {
		fmt.Println(pretty.String())
	} else {
		fmt.Println(string(out))
	}
	if resp.StatusCode >= 400 {
		return fmt.Errorf("HTTP %d", resp.StatusCode)
	}
	return nil
}
