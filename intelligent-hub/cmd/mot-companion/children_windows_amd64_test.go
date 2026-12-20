package main

import (
	"reflect"
	"strings"
	"testing"
)

func TestRoleEnvironment(t *testing.T) {
	for _, name := range []string{"MOT_VOICE_ALLOW_WAV_INJECTION", "MOT_VOICE_DISABLE_HW_AUDIO", "MOT_SESSION_PROVIDER_KEY",
		"MOT_PROVIDER_RELAY_TOKEN", "MOT_PRICE_PER_CALL", "MOT_SHERPA_BUNDLE_DIR", "MOT_AI_API_KEY", "G2A_HUB_RUNTIME_FILE",
		"OPENAI_API_KEY", "HTTPS_PROXY", "MOT_VOICE_ADMIN_TOKEN", "MOT_VOICE_TOKEN", "MOT_ORIGIN_URL"} {
		t.Setenv(name, "must-not-inherit")
	}
	l := launcher{operator: "account", keys: credentials{"origin", "provider", "game", "admin"}}
	for role, want := range map[string]map[string]string{
		"mot-game.exe":      {"MOT_VOICE_TOKEN": "game", "MOT_VOICE_URL": "v", "MOT_ORIGIN_URL": "o", "MOT_SESSION_ORIGIN_TOKEN": "origin"},
		"mot-voiced.exe":    {"MOT_VOICE_TOKEN": "game", "MOT_VOICE_ADMIN_TOKEN": "admin", "MOT_SHERPA_BUNDLE_DIR": "sherpa"},
		"mot-providerd.exe": {"MOT_PROVIDER_API_KEY": "provider"},
		"mot-platform.exe": {"MOT_VOICE_ADMIN_TOKEN": "admin", "MOT_VOICE_DAEMON_URL": "v", "MOT_SESSION_ORIGIN_TOKEN": "origin",
			"MOT_SESSION_PROVIDER_KEY": "provider", "MOT_SESSION_PROVIDER_URL": "p", "MOT_PLATFORM_OPERATOR_USER_ID": "account"},
	} {
		got := map[string]string{}
		for _, entry := range l.environment(role, "v", "p", "o") {
			key, value, _ := strings.Cut(entry, "=")
			if value == "must-not-inherit" {
				t.Fatalf("%s inherited %s", role, key)
			}
			if strings.HasPrefix(key, "MOT_") {
				got[key] = value
			}
		}
		if !reflect.DeepEqual(got, want) {
			t.Errorf("unexpected role environment for %s", role)
		}
	}
}

func TestPrivateStartupRecord(t *testing.T) {
	for _, record := range []string{"localhost:80", "127.0.0.1:0", "127.0.0.1:80/x", "127.0.0.1:65536", "127.0.0.1:8@remote:80", "127.0.0.1:080"} {
		if _, err := endpoint("ready "+record, "ready "); err == nil {
			t.Errorf("accepted %s", record)
		}
	}
	if url, err := endpoint("ready 127.0.0.1:12345", "ready "); err != nil || url != "http://127.0.0.1:12345" {
		t.Fatal("valid ready record rejected")
	}
}
