package store

import (
	"fmt"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
)

func TestColdCatalogOwnsNestedValues(t *testing.T) {
	nested := map[string]any{"labels": []any{"original", map[string]any{"value": "original"}}}
	data := NewHubStoreData()
	data.UpsertColdCatalog("slot", "full", map[string]model.ColdCatalogSlice{
		"catalog": {Entries: []map[string]any{{"name": "sample", "nested": nested}}},
	})
	nested["labels"].([]any)[0] = "changed by producer"
	for _, keywords := range [][]string{nil, {"sample"}} {
		hits, _ := data.QueryColdCatalog("slot", model.ContextQueryRequest{Keywords: keywords})
		labels := hits["catalog"].Entries[0]["nested"].(map[string]any)["labels"].([]any)
		if got := labels[0]; got != "original" {
			t.Fatalf("catalog shares nested input or output: %v", got)
		}
		if got := labels[1].(map[string]any)["value"]; got != "original" {
			t.Fatalf("catalog shares nested output map: %v", got)
		}
		labels[1].(map[string]any)["value"] = "changed by reader"
	}
	hits := data.PreFilterColdCatalog("slot", "sample", 5, 12)
	labels := hits["catalog"].Entries[0]["nested"].(map[string]any)["labels"].([]any)
	if labels[1].(map[string]any)["value"] != "original" {
		t.Fatal("prefilter exposed catalog-owned data")
	}
	labels[0] = "changed from prefilter"
	again, _ := data.QueryColdCatalog("slot", model.ContextQueryRequest{})
	if again["catalog"].Entries[0]["nested"].(map[string]any)["labels"].([]any)[0] != "original" {
		t.Fatal("prefilter result aliases the catalog")
	}
}

func BenchmarkColdCatalogPrefilter(b *testing.B) {
	data := NewHubStoreData()
	entries := make([]map[string]any, 1000)
	for i := range entries {
		entries[i] = map[string]any{"id": fmt.Sprintf("r-%04d", i), "name": fmt.Sprintf("通用样例 %d", i),
			"nested": map[string]any{"label": "benchmark fixture", "group": []any{"group A", "group B"}}}
	}
	data.UpsertColdCatalog("slot", "full", map[string]model.ColdCatalogSlice{"catalog": {Entries: entries}})
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		hits := data.PreFilterColdCatalog("slot", "通用样例 benchmark", 5, 12)
		if len(hits["catalog"].Entries) != 5 {
			b.Fatal("unexpected hit count")
		}
	}
}
