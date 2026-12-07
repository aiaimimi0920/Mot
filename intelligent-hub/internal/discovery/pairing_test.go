package discovery

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func runtimeTestPath(t *testing.T) string {
	t.Helper()
	root, err := os.Getwd()
	if err != nil {
		t.Fatal(err)
	}
	root, err = filepath.EvalSymlinks(root)
	if err != nil {
		t.Fatal(err)
	}
	dir, err := os.MkdirTemp(root, ".runtime-test-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		actual, err := filepath.EvalSymlinks(dir)
		if err != nil || !strings.HasPrefix(actual, root+string(os.PathSeparator)) {
			t.Errorf("refusing unsafe test directory cleanup: %s", dir)
			return
		}
		if err := os.RemoveAll(dir); err != nil {
			t.Errorf("cleanup test directory: %v", err)
		}
	})
	return filepath.Join(dir, "hub.runtime.json")
}

func TestDesktopRuntimePrivatePairingAndCleanup(t *testing.T) {
	path := runtimeTestPath(t)
	lease, err := AcquireDesktopRuntime(path)
	if err != nil {
		t.Fatal(err)
	}
	defer lease.Close()
	if err := lease.Write("127.0.0.1:1", "127.0.0.1:2", "127.0.0.1:3", "origin-secret", "core-secret"); err != nil {
		t.Fatal(err)
	}
	public, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(public), "secret") || strings.Contains(string(public), "token") {
		t.Fatal("public runtime manifest leaked a credential")
	}
	raw, err := os.ReadFile(path + ".pairing.json")
	if err != nil {
		t.Fatal(err)
	}
	var pairing PairingManifest
	if err := json.Unmarshal(raw, &pairing); err != nil || pairing.PID != os.Getpid() ||
		pairing.OriginToken != "origin-secret" || pairing.CoreToken != "core-secret" {
		t.Fatal("invalid private pairing manifest")
	}
	lease.Close()
	for _, owned := range []string{path, path + ".pairing.json"} {
		if _, err := os.Stat(owned); !os.IsNotExist(err) {
			t.Fatalf("owned runtime file was not cleaned up: %s", owned)
		}
	}
}

func TestDesktopRuntimeLockAndReplacementOwnership(t *testing.T) {
	path := runtimeTestPath(t)
	lease, err := AcquireDesktopRuntime(path)
	if err != nil {
		t.Fatal(err)
	}
	defer lease.Close()
	if duplicate, err := AcquireDesktopRuntime(path); err == nil {
		duplicate.Close()
		t.Fatal("concurrent desktop runtime ownership was allowed")
	}
	if err := lease.Write("127.0.0.1:1", "127.0.0.1:2", "127.0.0.1:3", "origin", "core"); err != nil {
		t.Fatal(err)
	}
	replacement := []byte(`{"owner":"another process"}`)
	if err := os.WriteFile(path, replacement, 0o600); err != nil {
		t.Fatal(err)
	}
	lease.Close()
	if actual, err := os.ReadFile(path); err != nil || string(actual) != string(replacement) {
		t.Fatal("cleanup deleted a replacement file it did not own")
	}
}

func TestDesktopRuntimeRefusesForeignFileAndHealthyHub(t *testing.T) {
	path := runtimeTestPath(t)
	original := []byte(`{"user_document":true}`)
	if err := os.WriteFile(path, original, 0o600); err != nil {
		t.Fatal(err)
	}
	if lease, err := AcquireDesktopRuntime(path); err == nil {
		lease.Close()
		t.Fatal("foreign file was accepted as a Hub manifest")
	}
	if actual, err := os.ReadFile(path); err != nil || string(actual) != string(original) {
		t.Fatal("foreign runtime file was modified")
	}
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(`{"status":"ok","g2a_version":"0.0.1","interface":"origin"}`))
	}))
	defer server.Close()
	manifest := RuntimeManifest{G2AVersion: "0.0.1", PID: os.Getpid(),
		OriginURL: server.URL, CoreURL: server.URL, DashboardURL: server.URL + "/"}
	raw, _ := json.Marshal(manifest)
	if err := os.WriteFile(path, raw, 0o600); err != nil {
		t.Fatal(err)
	}
	if lease, err := AcquireDesktopRuntime(path); err == nil {
		lease.Close()
		t.Fatal("healthy existing Hub was replaced")
	}
}

func TestDesktopRuntimeRejectsUnsafeEndpointsAndPaths(t *testing.T) {
	for _, endpoint := range []string{
		"http://localhost:80", "http://0.0.0.0:80", "https://127.0.0.1:80",
		"http://token@127.0.0.1:80", "http://127.0.0.1:80/other", "http://127.0.0.1:80/?token=x",
	} {
		if literalLoopbackHTTP(endpoint) {
			t.Fatalf("unsafe local pairing endpoint accepted: %s", endpoint)
		}
	}
	for _, endpoint := range []string{"http://127.0.0.1:1", "http://[::1]:2/"} {
		if !literalLoopbackHTTP(endpoint) {
			t.Fatalf("literal loopback endpoint rejected: %s", endpoint)
		}
	}
	if _, err := desktopRuntimePath(""); err == nil {
		t.Fatal("empty runtime path accepted")
	}
	if runtime.GOOS == "windows" {
		for _, path := range []string{`Z:\g2a\hub.runtime.json`, `\\192.168.15.200\home\hub.runtime.json`} {
			if _, err := desktopRuntimePath(path); err == nil {
				t.Fatal("nonlocal runtime path accepted")
			}
		}
	}
	path := runtimeTestPath(t)
	if err := os.Mkdir(path, 0o700); err != nil {
		t.Fatal(err)
	}
	if _, err := AcquireDesktopRuntime(path); err == nil {
		t.Fatal("directory accepted as a runtime file")
	}
}
