package store

import (
	"fmt"
	"reflect"
	"strings"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
)

func TestColdBriefSeedsAreBoundedAndExact(t *testing.T) {
	brief := map[string]any{
		"active": []any{map[string]any{"name": "  可见对象  ", "status_note": "无关说明"}},
		"held":   []string{" Part-03 ", "part-03", "READY", "字", strings.Repeat("字", 25)},
		"deep":   map[string]any{"more": map[string]any{"nested": []any{"深层对象"}}},
		"format": "无关格式",
	}
	if got, want := coldBriefSeeds(brief), (map[string]struct{}{"可见对象": {}, "part-03": {}}); !reflect.DeepEqual(got, want) {
		t.Fatalf("seed mismatch: got %v, want %v", got, want)
	}
	many := make([]string, 30)
	for i := range many {
		many[i] = fmt.Sprintf("ref-%02d", i)
	}
	brief = map[string]any{"active": many}
	seeds := coldBriefSeeds(brief)
	if len(seeds) != 24 {
		t.Fatalf("seed limit: %d", len(seeds))
	}
	for _, value := range many[:24] {
		if _, ok := seeds[value]; !ok {
			t.Fatalf("missing seed %q", value)
		}
	}

	d := NewHubStoreData()
	d.UpsertColdCatalog("slot", "full", map[string]model.ColdCatalogSlice{
		"reference": {Entries: []map[string]any{{"name": "可见对象"}, {"sku": "PARt-03"}}},
		"unrelated": {Entries: []map[string]any{
			{"name": "可见对象附录"}, {"description": "可见对象"}, {"id": "prefix-part-03"},
		}},
		"explicit": {Entries: []map[string]any{{"name": "明确对象"}}},
	})
	brief = map[string]any{"active": []string{"可见对象", "part-03"}}
	if old := d.PreFilterColdCatalog("slot", "请介绍它", 0, 0); old != nil {
		t.Fatalf("legacy command-only behavior changed: %+v", old)
	}
	hits := d.PreFilterColdCatalogWithBrief("slot", "请介绍它", brief, 0, 0)
	if len(hits) != 1 || len(hits["reference"].Entries) != 2 || hits["reference"].Entries[0]["name"] != "可见对象" {
		t.Fatalf("brief must match only exact primary terms or IDs in original order: %+v", hits)
	}
	hits = d.PreFilterColdCatalogWithBrief("slot", "请介绍明确对象", brief, 0, 1)
	if len(hits) != 1 || len(hits["explicit"].Entries) != 1 {
		t.Fatalf("explicit command hit must outrank auxiliary seeds: %+v", hits)
	}
	if hits := d.PreFilterColdCatalogWithBrief("slot", " \t ", brief, 0, 0); hits != nil {
		t.Fatalf("blank command must not seed retrieval: %+v", hits)
	}
}

func coldReferenceFixture(extraRows int) *HubStoreData {
	d := NewHubStoreData()
	inventory := []map[string]any{
		{"id": "material-001", "meta": map[string]any{"qty": 7, "more": []string{"material-003"}}},
		{"id": "material-002"},
		{"id": "material-003"},
	}
	for i := 0; i < extraRows; i++ {
		inventory = append(inventory, map[string]any{"id": fmt.Sprintf("spare-%04d", i)})
	}
	d.UpsertColdCatalog("slot", "full", map[string]model.ColdCatalogSlice{
		"assembly": {Entries: []map[string]any{
			{"id": "plan-01", "inputs": []any{" MATERIAL-001 ", "material-001", "prefix-material-002",
				map[string]any{"location": "BIN-A"}},
			},
		}},
		"inventory": {Entries: inventory},
		"locations": {Entries: []map[string]any{
			{"id": "bin-a", "number": 9}, {"name": "bin-a"},
		}},
	})
	d.UpsertColdCatalog("another-slot", "full", map[string]model.ColdCatalogSlice{
		"private": {Entries: []map[string]any{{"id": "material-001"}}},
	})
	return d
}

func TestColdQueryAddsOnlyOneHopAndOwnsRelatedEntries(t *testing.T) {
	d := coldReferenceFixture(0)
	req := model.ContextQueryRequest{SliceKeys: []string{"assembly"}, EntryIDs: []string{"plan-01"}}
	for i := 0; i < 2; i++ {
		hits, total := d.QueryColdCatalog("slot", req)
		if total != 3 || len(hits) != 3 || len(hits["inventory"].Entries) != 1 || len(hits["locations"].Entries) != 1 {
			t.Fatalf("expected one primary and two exact local references, got %d %+v", total, hits)
		}
		row := hits["inventory"].Entries[0]
		if row["id"] != "material-001" || hits["locations"].Entries[0]["number"] != 9 {
			t.Fatalf("wrong reference targets: %+v", hits)
		}
		meta := row["meta"].(map[string]any)
		if meta["qty"] != 7 || meta["more"].([]string)[0] != "material-003" {
			t.Fatalf("returned row aliased index: %+v", row)
		}
		meta["qty"] = 0
		meta["more"].([]string)[0] = "changed"
	}
	hits, total := d.QueryColdCatalog("slot", model.ContextQueryRequest{SliceKeys: []string{"assembly"}})
	if total != 1 || len(hits) != 1 {
		t.Fatalf("unfiltered listing must not expand references: %d %+v", total, hits)
	}
	d.UpsertColdCatalog("slot", "upsert", map[string]model.ColdCatalogSlice{"inventory": {}})
	if hits, total := d.QueryColdCatalog("slot", req); total != 2 || len(hits["inventory"].Entries) != 0 {
		t.Fatalf("removed slice still present in the ID index: %d %+v", total, hits)
	}
}

func TestColdQueryRelatedLimitPreservesPrimaryRanking(t *testing.T) {
	d := NewHubStoreData()
	ids := make([]string, 9)
	inventory := make([]map[string]any, 10)
	inventory[0] = map[string]any{"id": "primary-first"}
	for i := range ids {
		ids[i] = fmt.Sprintf("ref-%02d", i)
		inventory[i+1] = map[string]any{"id": ids[i]}
	}
	d.UpsertColdCatalog("slot", "full", map[string]model.ColdCatalogSlice{
		"assembly":  {Entries: []map[string]any{{"id": "entry-main", "requires": ids}}},
		"inventory": {Entries: inventory},
	})
	for _, limit := range []int{1, 50} {
		req := model.ContextQueryRequest{EntryIDs: []string{"entry-main", "primary-first"}, LimitPerSlice: limit}
		hits, count := d.QueryColdCatalog("slot", req)
		inv := hits["inventory"]
		want := min(limit, 8)
		if len(inv.Entries) != 1+want || count != 2+want || !inv.Truncated || inv.Entries[0]["id"] != "primary-first" {
			t.Fatalf("cap or primary order changed for limit %d: %+v", limit, inv)
		}
		for i, entry := range inv.Entries[1:] {
			if entry["id"] != ids[i] {
				t.Fatalf("unstable reference order: %+v", inv)
			}
		}
	}
}

func BenchmarkColdCatalogSingleHop(b *testing.B) {
	d := coldReferenceFixture(3500)
	req := model.ContextQueryRequest{SliceKeys: []string{"assembly"}, EntryIDs: []string{"plan-01"}}
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		_, total := d.QueryColdCatalog("slot", req)
		if total != 3 {
			b.Fatal(total)
		}
	}
}
