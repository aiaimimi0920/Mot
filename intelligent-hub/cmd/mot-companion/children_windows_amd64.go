package main

import (
	"bufio"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"time"
)

const loopback = "127.0.0.1:0"

type credentials struct{ origin, provider, game, admin string }

func freshCredentials() (credentials, error) {
	var c credentials
	for _, key := range []*string{&c.origin, &c.provider, &c.game, &c.admin} {
		var b [32]byte
		if _, err := rand.Read(b[:]); err != nil {
			return credentials{}, err
		}
		*key = hex.EncodeToString(b[:])
	}
	return c, nil
}

type launcher struct {
	root, data, operator string
	headless, useAI      bool
	keys                 credentials
	exits                chan error
	deadline             <-chan time.Time
}

var localFolders = []string{"USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP", "ProgramData", "ProgramFiles", "CommonProgramFiles"}

func (l *launcher) environment(name, voice, provider, origin string) []string {
	// Never append the parent environment: discovery, proxies, test hooks and
	// alternate API endpoints must not be inherited by any of the four roles.
	env := []string{"SystemRoot=C:\\Windows", "windir=C:\\Windows",
		"PATH=C:\\Windows\\System32;C:\\Windows;C:\\Windows\\System32\\WindowsPowerShell\\v1.0"}
	for _, key := range localFolders {
		if v := os.Getenv(key); v != "" {
			env = append(env, key+"="+v)
		}
	}
	c := l.keys
	switch name {
	case "mot-voiced.exe":
		env = append(env, "MOT_VOICE_TOKEN="+c.game, "MOT_VOICE_ADMIN_TOKEN="+c.admin,
			"MOT_SHERPA_BUNDLE_DIR="+filepath.Join(l.root, "sherpa"))
		if l.headless {
			env = append(env, "MOT_VOICE_DISABLE_HW_AUDIO=1")
		}
	case "mot-providerd.exe":
		env = append(env, "MOT_PROVIDER_API_KEY="+c.provider)
		if l.useAI {
			for _, key := range []string{"MOT_AI_BASE_URL", "MOT_AI_API_KEY", "MOT_AI_MODEL", "MOT_AI_STYLE", "MOT_AI_PROFILE"} {
				if v := os.Getenv(key); v != "" {
					env = append(env, key+"="+v)
				}
			}
		}
	case "mot-platform.exe":
		if l.operator != "" {
			env = append(env, "MOT_SESSION_PROVIDER_KEY="+c.provider, "MOT_SESSION_PROVIDER_URL="+provider,
				"MOT_SESSION_ORIGIN_TOKEN="+c.origin, "MOT_PLATFORM_OPERATOR_USER_ID="+l.operator,
				"MOT_VOICE_ADMIN_TOKEN="+c.admin, "MOT_VOICE_DAEMON_URL="+voice)
		}
	case "mot-game.exe":
		env = append(env, "MOT_SESSION_ORIGIN_TOKEN="+c.origin, "MOT_ORIGIN_URL="+origin,
			"MOT_VOICE_TOKEN="+c.game, "MOT_VOICE_URL="+voice)
	}
	return env
}

func (l *launcher) start(name string, env []string, args ...string) (string, error) {
	cmd := exec.Command(filepath.Join(l.root, name), args...)
	cmd.Dir, cmd.Env = l.root, env
	cmd.SysProcAttr = &syscall.SysProcAttr{CreationFlags: 0x08000000} // CREATE_NO_WINDOW (console only)
	game := name == "mot-game.exe"
	var pipe io.ReadCloser
	var err error
	if name == "mot-voiced.exe" {
		pipe, err = cmd.StderrPipe()
	} else if !game {
		pipe, err = cmd.StdoutPipe()
	}
	if err != nil {
		return "", err
	}
	if err := cmd.Start(); err != nil {
		return "", fmt.Errorf("start %s: %w", name, err)
	}
	go func() {
		err := cmd.Wait()
		if !game || err != nil {
			err = fmt.Errorf("%s exited (code %d)", name, cmd.ProcessState.ExitCode())
		}
		l.exits <- err
	}()
	if game {
		return "", nil
	}
	ready := make(chan string, 1)
	go func() {
		// Read one bounded startup record, then drain without logging any
		// application content, including stderr on error paths.
		reader := bufio.NewReader(pipe)
		line, err := reader.ReadSlice('\n')
		if err == nil {
			ready <- strings.TrimSuffix(strings.TrimSuffix(string(line), "\n"), "\r")
		} else {
			close(ready)
		}
		_, _ = io.Copy(io.Discard, reader)
	}()
	select {
	case line := <-ready:
		if line == "" {
			return "", fmt.Errorf("no startup record from %s", name)
		}
		return line, nil
	case err := <-l.exits:
		return "", err
	case <-l.deadline:
		return "", fmt.Errorf("startup timeout: %s", name)
	}
}

func endpoint(line, prefix string) (string, error) {
	port, ok := strings.CutPrefix(line, prefix+"127.0.0.1:")
	n, err := strconv.ParseUint(port, 10, 16)
	if !ok || err != nil || n == 0 || strconv.FormatUint(n, 10) != port {
		return "", errors.New("invalid private service address")
	}
	return "http://127.0.0.1:" + port, nil
}
