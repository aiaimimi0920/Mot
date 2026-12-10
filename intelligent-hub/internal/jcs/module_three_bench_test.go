package jcs

import "testing"

func BenchmarkJCSCanonicalizeAndDigest(b *testing.B) {
	value := map[string]any{
		"slot_id": "benchmark", "epoch": 1, "rev": 42,
		"state_brief": map[string]any{
			"阶段": "准备中", "🧭": "north", "\ue000": "\t<details>\u0001",
			"score": 250.125, "fraction": 1e-8, "position": []any{1, 2, 1e22},
		},
		"active_methods": []any{
			map[string]any{"method_id": "inspect", "actor": "player", "readiness": "ready", "targets": []any{}},
			map[string]any{"method_id": "interact", "actor": "player", "readiness": "staged", "targets": []any{map[string]any{"id": "南侧", "label": "exploration destination"}}},
		},
	}
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		raw, err := CanonicalizeUTF8(value)
		if err != nil || len(raw) == 0 {
			b.Fatal(err)
		}
		digest, err := DigestSHA256("context", value)
		if err != nil || len(digest) != 71 {
			b.Fatal(err)
		}
	}
}
