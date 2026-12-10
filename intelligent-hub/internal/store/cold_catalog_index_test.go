package store

import (
	"fmt"
	"reflect"
	"strings"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
)

func TestColdPostingResultsMatchFullScan(t *testing.T) {
	indexed := NewHubStoreData()
	catalog := map[string]model.ColdCatalogSlice{}
	for _, key := range []string{"a", "b", "c"} {
		entries := make([]map[string]any, 145)
		for i := range entries {
			entries[i] = map[string]any{"id": fmt.Sprintf("%s%d", key, i),
				"name": "海岸灯塔", "summary": "cold 金色航运", "alias": "report", "tags": []any{"可用", "blue"}}
		}
		entries[2] = map[string]any{"id": "rare-key", "name": "海岸灯塔档案", "summary": "x y"}
		entries[64] = map[string]any{"id": "rare-key", "name": "相邻条目", "summary": "x y"}
		entries[65] = map[string]any{"id": "boundary", "name": "x", "summary": "y"}
		catalog[key] = model.ColdCatalogSlice{Title: key + " 航运", Tags: []string{"导航", "x"}, Entries: entries}
	}
	indexed.UpsertColdCatalog("slot", "full", catalog)
	unindexed := indexed.Clone()
	byKey := make(map[string]*IndexedColdSlice)
	for k, sl := range indexed.coldCatalogs["slot"].byKey {
		cp := *sl
		cp.flatIndex, cp.termIndex = nil, nil
		byKey[k] = &cp
	}
	unindexed.coldCatalogs["slot"] = newColdBucket(byKey)
	for _, cmd := range []string{"帮我找海岸灯塔", "a 航运", "【x y】", "\"é\"", "查询 rare-key", "report 蓝色航运", "无命中", "边界 导航"} {
		for _, limit := range []int{1, 5, 50, 90} {
			got := indexed.PreFilterColdCatalog("slot", cmd, limit, 69)
			want := unindexed.PreFilterColdCatalog("slot", cmd, limit, 69)
			if !reflect.DeepEqual(got, want) {
				t.Fatalf("prefilter %q at %d differs from exact scan", cmd, limit)
			}
		}
	}
	for _, req := range []model.ContextQueryRequest{
		{EntryIDs: []string{"rare-key", "rare-key", "a2"}, Keywords: []string{"海岸灯塔", "金色航运档案"}},
		{Keywords: []string{"x y", "海", "report"}},
		{SliceKeys: []string{"a", "航运", "b"}, Keywords: []string{"no-hit"}},
		{SliceKeys: []string{"b"}, LimitPerSlice: 1},
		{Keywords: []string{"report"}, LimitPerSlice: 50},
	} {
		got, n := indexed.QueryColdCatalog("slot", req)
		want, m := unindexed.QueryColdCatalog("slot", req)
		if n != m || !reflect.DeepEqual(got, want) {
			t.Fatalf("query %+v differs from exact scan", req)
		}
	}
	hits, _ := indexed.QueryColdCatalog("slot", model.ContextQueryRequest{SliceKeys: []string{"a"}, Keywords: []string{"report"}, LimitPerSlice: 3})
	for i, want := range []string{"a0", "a1", "a3"} {
		if hits["a"].Entries[i]["id"] != want || !hits["a"].Truncated {
			t.Fatalf("incorrect original-index tiebreak: %v", hits["a"])
		}
	}
}

func TestColdSnapshotRollbackAndLargeSliceFallback(t *testing.T) {
	p, err := NewPersistencePort("")
	if err != nil {
		t.Fatal(err)
	}
	defer p.Close()
	slices := map[string]model.ColdCatalogSlice{
		"b": {Tags: []string{"original"}, Entries: []map[string]any{{"name": "oversized", "body": strings.Repeat("x", 1<<19)}}},
		"a": {Entries: []map[string]any{{"name": "smaller"}}},
	}
	_, _ = MutateMemoryOnly(p, func(d *HubStoreData) (bool, *model.G2AError) {
		d.UpsertColdCatalog("slot", "full", slices)
		return true, nil
	})
	_, rejected := Atomic(p, func(d *HubStoreData) (bool, *model.G2AError) {
		d.UpsertColdCatalog("slot", "upsert", map[string]model.ColdCatalogSlice{"b": {}})
		return false, model.NewError(model.ErrResourceLimit, 429, "test rollback")
	})
	if rejected == nil {
		t.Fatal("transaction should fail")
	}
	_, _ = ReadOnly(p, func(d *HubStoreData) (bool, *model.G2AError) {
		desc := d.ColdCatalogIndexForSlot("slot")
		if len(desc) != 2 || desc[0].SliceKey != "a" || desc[1].Tags[0] != "original" {
			t.Fatalf("invalid restored descriptors: %+v", desc)
		}
		desc[1].Tags[0] = "changed"
		if d.ColdCatalogIndexForSlot("slot")[1].Tags[0] != "original" {
			t.Fatal("descriptor tags aliased")
		}
		hits, count := d.QueryColdCatalog("slot", model.ContextQueryRequest{Keywords: []string{"oversized"}})
		if count != 1 || len(hits["b"].Entries) != 1 {
			t.Fatal("scan fallback lost a match")
		}
		return true, nil
	})
}
