package discovery

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"time"
)

type PairingManifest struct {
	G2AVersion   string `json:"g2a_version"`
	PID          int    `json:"pid"`
	OriginURL    string `json:"origin_url"`
	CoreURL      string `json:"core_url"`
	DashboardURL string `json:"dashboard_url"`
	OriginToken  string `json:"origin_token"`
	CoreToken    string `json:"core_token"`
}

// DesktopRuntime owns a lifetime lock and only removes files it wrote unchanged.
type DesktopRuntime struct {
	Path       string
	lock       *os.File
	ledgerLock *os.File
	owned      map[string][]byte
}

func AcquireDesktopRuntime(path string) (*DesktopRuntime, error) {
	path, err := desktopRuntimePath(path)
	if err != nil {
		return nil, err
	}
	lock, err := lockRuntimeFile(path + ".lock")
	if err != nil {
		return nil, fmt.Errorf("desktop runtime already in use or unavailable: %w", err)
	}
	r := &DesktopRuntime{Path: path, lock: lock, owned: make(map[string][]byte)}
	if err := r.checkExisting(); err != nil {
		_ = lock.Close()
		return nil, err
	}
	return r, nil
}

func desktopRuntimePath(path string) (string, error) {
	if strings.TrimSpace(path) == "" {
		return "", fmt.Errorf("desktop runtime path is empty")
	}
	absolute, err := filepath.Abs(path)
	if err != nil {
		return "", err
	}
	if err := requireLocalVolume(absolute); err != nil {
		return "", err
	}
	// Check the nearest existing parent before creating anything through a link.
	for parent := filepath.Dir(absolute); ; parent = filepath.Dir(parent) {
		real, err := filepath.EvalSymlinks(parent)
		if err == nil {
			if err := requireLocalVolume(real); err != nil {
				return "", err
			}
			break
		}
		if !errors.Is(err, os.ErrNotExist) || parent == filepath.Dir(parent) {
			return "", fmt.Errorf("resolve desktop runtime directory: %w", err)
		}
	}
	if err := os.MkdirAll(filepath.Dir(absolute), 0o700); err != nil {
		return "", err
	}
	for _, candidate := range []string{absolute, absolute + ".pairing.json", absolute + ".lock"} {
		if info, err := os.Lstat(candidate); err == nil && !info.Mode().IsRegular() {
			return "", fmt.Errorf("desktop runtime target must be a regular file: %s", candidate)
		} else if err != nil && !errors.Is(err, os.ErrNotExist) {
			return "", err
		}
	}
	return absolute, nil
}

func requireLocalVolume(path string) error {
	if runtime.GOOS == "windows" && !strings.EqualFold(filepath.VolumeName(path), "C:") {
		return fmt.Errorf("desktop runtime and credentials must be on local C: drive")
	}
	return nil
}

func (r *DesktopRuntime) checkExisting() error {
	for _, path := range []string{r.Path, r.Path + ".pairing.json"} {
		raw, err := os.ReadFile(path)
		if errors.Is(err, os.ErrNotExist) {
			continue
		}
		if err != nil {
			return err
		}
		var manifest RuntimeManifest
		if err := json.Unmarshal(raw, &manifest); err != nil || manifest.PID <= 0 ||
			manifest.G2AVersion != "0.0.1" || !literalLoopbackHTTP(manifest.OriginURL) ||
			!literalLoopbackHTTP(manifest.CoreURL) || !literalLoopbackHTTP(manifest.DashboardURL) {
			return fmt.Errorf("refusing to replace an unrecognized desktop runtime file: %s", path)
		}
		if path != r.Path {
			var pairing PairingManifest
			if err := json.Unmarshal(raw, &pairing); err != nil || pairing.OriginToken == "" ||
				pairing.CoreToken == "" || pairing.OriginToken == pairing.CoreToken {
				return fmt.Errorf("refusing to replace an unrecognized desktop pairing file: %s", path)
			}
		}
		if healthyHub(manifest.OriginURL, "origin") || healthyHub(manifest.CoreURL, "core") {
			return fmt.Errorf("a healthy Hub already owns desktop runtime (pid %d)", manifest.PID)
		}
	}
	return nil
}

func literalLoopbackHTTP(raw string) bool {
	u, err := url.Parse(raw)
	if err != nil || u.Scheme != "http" || u.User != nil || u.RawQuery != "" ||
		u.Fragment != "" || u.Port() == "" || (u.Path != "" && u.Path != "/") {
		return false
	}
	ip := net.ParseIP(u.Hostname())
	return ip != nil && ip.IsLoopback()
}

func healthyHub(baseURL, kind string) bool {
	client := &http.Client{
		Timeout:   750 * time.Millisecond,
		Transport: &http.Transport{Proxy: nil},
		CheckRedirect: func(_ *http.Request, _ []*http.Request) error {
			return http.ErrUseLastResponse
		},
	}
	defer client.CloseIdleConnections()
	response, err := client.Get(strings.TrimRight(baseURL, "/") + "/g2a/v1/health")
	if err != nil {
		return false
	}
	defer response.Body.Close()
	var body struct {
		Status     string `json:"status"`
		G2AVersion string `json:"g2a_version"`
		Interface  string `json:"interface"`
	}
	return response.StatusCode == http.StatusOK &&
		json.NewDecoder(io.LimitReader(response.Body, 4096)).Decode(&body) == nil &&
		body.Status == "ok" && body.G2AVersion == "0.0.1" && body.Interface == kind
}

func (r *DesktopRuntime) Write(originAddr, coreAddr, consentAddr, originToken, coreToken string) error {
	if r.lock == nil {
		return fmt.Errorf("desktop runtime ownership has already been released")
	}
	manifest := RuntimeManifest{
		G2AVersion: "0.0.1", PID: os.Getpid(), StartedAtMs: time.Now().UnixMilli(),
		OriginURL: "http://" + originAddr, CoreURL: "http://" + coreAddr,
		DashboardURL: "http://" + consentAddr + "/",
	}
	if !literalLoopbackHTTP(manifest.OriginURL) || !literalLoopbackHTTP(manifest.CoreURL) ||
		!literalLoopbackHTTP(manifest.DashboardURL) || originToken == "" || coreToken == "" || originToken == coreToken {
		return fmt.Errorf("invalid desktop pairing endpoints or credentials")
	}
	pairing := PairingManifest{
		G2AVersion: manifest.G2AVersion, PID: manifest.PID,
		OriginURL: manifest.OriginURL, CoreURL: manifest.CoreURL, DashboardURL: manifest.DashboardURL,
		OriginToken: originToken, CoreToken: coreToken,
	}
	for _, entry := range []struct {
		path  string
		value any
	}{{r.Path + ".pairing.json", pairing}, {r.Path, manifest}} {
		raw, err := json.MarshalIndent(entry.value, "", "  ")
		if err != nil {
			return err
		}
		if err := writePrivateFile(entry.path, raw); err != nil {
			return err
		}
		r.owned[entry.path] = raw
	}
	return nil
}

func writePrivateFile(path string, raw []byte) error {
	file, err := os.CreateTemp(filepath.Dir(path), ".g2a-runtime-*")
	if err != nil {
		return err
	}
	temp := file.Name()
	defer os.Remove(temp)
	// Apply file-only ACL before writing the first credential byte.
	if err := secureRuntimeFile(temp); err != nil {
		_ = file.Close()
		return err
	}
	if _, err := file.Write(raw); err != nil {
		_ = file.Close()
		return err
	}
	if err := file.Sync(); err != nil {
		_ = file.Close()
		return err
	}
	if err := file.Close(); err != nil {
		return err
	}
	return os.Rename(temp, path)
}

func (r *DesktopRuntime) Close() {
	for path, expected := range r.owned {
		// Never follow a replacement link, nor delete another process's replacement.
		info, err := os.Lstat(path)
		if err != nil || !info.Mode().IsRegular() {
			continue
		}
		if actual, err := os.ReadFile(path); err == nil && bytes.Equal(actual, expected) {
			_ = os.Remove(path)
		}
	}
	r.owned = nil
	if r.ledgerLock != nil {
		_ = r.ledgerLock.Close()
		r.ledgerLock = nil
	}
	if r.lock != nil {
		_ = r.lock.Close()
		r.lock = nil
	}
}
