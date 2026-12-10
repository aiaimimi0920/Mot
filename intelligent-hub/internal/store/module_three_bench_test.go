package store

import (
	"fmt"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
)

func coldBenchmarkData() *HubStoreData {
	slices := make(map[string]model.ColdCatalogSlice, 6)
	for s := 0; s < 6; s++ {
		entries := make([]map[string]any, 200+s*160)
		for i := range entries {
			entries[i] = map[string]any{"id": fmt.Sprintf("sector-%d-%04d", s, i),
				"name": fmt.Sprintf("北侧档案 %d-%d", s, i), "summary": "record archive"}
		}
		if s == 5 {
			entries[42]["name"] = "蓝色航运记录"
		}
		slices[fmt.Sprintf("sector-%d", s)] = model.ColdCatalogSlice{Title: fmt.Sprintf("部门 %d", s), Entries: entries}
	}
	data := NewHubStoreData()
	data.UpsertColdCatalog("slot", "full", slices)
	return data
}

func BenchmarkColdCatalogPrefilterSparse(b *testing.B) {
	data := coldBenchmarkData()
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		if len(data.PreFilterColdCatalog("slot", "请找蓝色航运记录", 5, 12)["sector-5"].Entries) != 1 {
			b.Fatal("unexpected hits")
		}
	}
}

func BenchmarkColdCatalogQuery(b *testing.B) {
	data := coldBenchmarkData()
	req := model.ContextQueryRequest{EntryIDs: []string{"sector-2-0008"}, Keywords: []string{"蓝色航运档案"}}
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		hits, _ := data.QueryColdCatalog("slot", req)
		if len(hits["sector-2"].Entries) == 0 || len(hits["sector-5"].Entries) == 0 {
			b.Fatal("unexpected hits")
		}
	}
}
