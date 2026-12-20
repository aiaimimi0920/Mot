// mot-companion is the private Windows x64 entry point, not a service installer.
package main

import (
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"time"
)

func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, "mot-companion:", err)
		os.Exit(1)
	}
}

func run() error {
	l := &launcher{exits: make(chan error, 4)}
	setup := flag.Bool("setup", false, "register or look up a local account; no game or voice")
	flag.StringVar(&l.data, "data", "", "dedicated absolute local profile directory")
	flag.StringVar(&l.operator, "operator", "", "existing account ID in this profile")
	flag.BoolVar(&l.headless, "headless", false, "headless game and no hardware audio")
	flag.BoolVar(&l.useAI, "use-env-ai", false, "pass explicit MOT_AI_* settings to Provider only")
	flag.Parse()
	if flag.NArg() != 0 || l.data == "" || *setup != (l.operator == "") || (*setup && (l.useAI || l.headless)) {
		return errors.New("specify --data and exactly one of --setup or --operator ID")
	}
	if l.useAI && strings.TrimSpace(os.Getenv("MOT_AI_BASE_URL")) == "" {
		return errors.New("--use-env-ai requires MOT_AI_BASE_URL")
	}
	exe, err := os.Executable()
	if err != nil {
		return err
	}
	l.root, l.data = filepath.Dir(exe), filepath.Clean(l.data)
	for _, key := range localFolders {
		if value := os.Getenv(key); value != "" && localDirectory(filepath.Clean(value)) != nil {
			return fmt.Errorf("%s must be an existing local C: folder", key)
		}
	}
	files, err := verifyRuntime(l.root)
	if err != nil {
		return err
	}
	defer runtime.KeepAlive(files)
	if err := lockProfile(l.root, l.data, *setup); err != nil {
		return err
	}
	if err := bindJob(); err != nil {
		return fmt.Errorf("cannot isolate companion processes: %w", err)
	}
	l.deadline = time.After(time.Minute)
	mode, voice, provider := "setup", "", ""
	if !*setup {
		mode = "session"
		l.keys, err = freshCredentials()
		if err != nil {
			return err
		}
		voice, provider, err = l.services()
		if err != nil {
			return err
		}
	}
	line, err := l.start("mot-platform.exe", l.environment("mot-platform.exe", voice, provider, ""),
		"--desktop", mode, "--platform-db", filepath.Join(l.data, "accounts.json"))
	if err != nil {
		return fmt.Errorf("%w (check profile and operator ID)", err)
	}
	var ports struct {
		UI     string `json:"ui_addr"`
		Origin string `json:"origin_addr"`
	}
	if err := json.Unmarshal([]byte(line), &ports); err != nil {
		return errors.New("invalid private platform startup record")
	}
	ui, err := endpoint(ports.UI, "")
	if err != nil {
		return err
	}
	if !*setup {
		origin, err := endpoint(ports.Origin, "")
		if err != nil {
			return err
		}
		args := []string{"--main-pack", filepath.Join(l.root, "game.zip")}
		if l.headless {
			args = append(args, "--headless")
		}
		if _, err := l.start("mot-game.exe", l.environment("mot-game.exe", voice, "", origin), args...); err != nil {
			return err
		}
		if err := l.waitController(voice); err != nil {
			return err
		}
	}
	// This is the UI entry point, not evidence that an LLM or ASR is ready.
	fmt.Printf("MOT_COMPANION_UI %s\n", ui)
	return <-l.exits
}

func (l *launcher) services() (string, string, error) {
	line, err := l.start("mot-voiced.exe", l.environment("mot-voiced.exe", "", "", ""),
		"--listen", loopback, "--no-config-file")
	if err != nil {
		return "", "", err
	}
	voice, err := endpoint(line, "[mot-voiced] listening on http://")
	if err != nil {
		return "", "", err
	}
	line, err = l.start("mot-providerd.exe", l.environment("mot-providerd.exe", "", "", ""),
		"--listen", loopback, "--provider-id", "mot-local", "--planner", "llm", "--ai-settings", "session",
		"--desktop-billing-user", l.operator, "--db", filepath.Join(l.data, "provider.sqlite"))
	if err != nil {
		return "", "", err
	}
	provider, err := endpoint(line, "MOT_PROVIDER_READY ")
	return voice, provider, err
}
