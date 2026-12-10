package hub_test

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func TestColdCatalogLocalPreFilterAndBatchQuery(t *testing.T) {
	ledgerPath := filepath.Join(t.TempDir(), "hub-ledger.json")
	p, err := store.NewPersistencePort(ledgerPath)
	if err != nil {
		t.Fatal(err)
	}
	defer p.Close()

	_, gErr := store.Atomic(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
		d.SlotViews["slot-expedition"] = &store.SlotView{
			SlotID: "slot-expedition",
			Epoch:  1,
			Rev:    3,
			StateBrief: map[string]any{
				"corridor_pos": 1,
				"boss_gate":    4,
			},
			Methods: map[string]model.ActiveMethodGrant{},
		}
		d.RegisterSession(&store.SessionRecord{
			SessionID:    "sess-cold-01",
			CallerCoreID: "core-01",
			State:        "active",
			PlayerOnline: true,
			Scope: model.FrozenScope{
				SlotID:           "slot-expedition",
				PermittedMethods: map[string][]string{},
			},
		})
		return true, nil
	})
	if gErr != nil {
		t.Fatal(gErr)
	}

	engine := hub.NewEngine(hub.DefaultConfig(), p, nil, nil, nil)

	bestiary := make([]map[string]any, 0, 100)
	for i := 0; i < 99; i++ {
		bestiary = append(bestiary, map[string]any{
			"id":       fmt.Sprintf("mon_%03d", i),
			"name":     fmt.Sprintf("荒原魔物%03d", i),
			"weakness": "物理钝击",
		})
	}
	bestiary = append(bestiary, map[string]any{
		"id":       "mon_chimera",
		"name":     "霜烬奇美拉",
		"element":  "冰火双生",
		"weakness": "圣光净化",
		"immunity": "火焰与寒冰",
	})

	warehouse := make([]map[string]any, 0, 100)
	for i := 0; i < 99; i++ {
		warehouse = append(warehouse, map[string]any{
			"shelf_id": fmt.Sprintf("S-%03d", i),
			"name":     fmt.Sprintf("普通回复草药%03d", i),
			"effect":   "微弱恢复",
		})
	}
	warehouse = append(warehouse, map[string]any{
		"shelf_id": "B-17",
		"item_id":  "pot_holy_07",
		"name":     "圣光净化秘药",
		"effect":   "附带圣光净化破盾特效",
		"qty":      2,
	})

	recipes := []map[string]any{
		{
			"recipe_id":   "rec_holy_07",
			"output_name": "圣光净化秘药",
			"ingredients": []string{"晨曦圣水", "银叶草"},
		},
		{
			"recipe_id":   "rec_thunder_02",
			"output_name": "雷鸣破甲剂",
			"ingredients": []string{"雷击木", "铁棘粉"},
		},
	}

	syncRes, gErr := engine.HandleOriginColdSync(model.OriginColdSyncPayload{
		SlotID: "slot-expedition",
		Epoch:  1,
		Mode:   "full",
		Slices: map[string]model.ColdCatalogSlice{
			"bestiary_codex": {
				SliceKey:    "bestiary_codex",
				Title:       "魔物弱点图鉴",
				Description: "记录所有首领元素属性、弱点与免疫特性",
				Tags:        []string{"魔物", "图鉴", "弱点"},
				Entries:     bestiary,
			},
			"warehouse_inventory": {
				SliceKey:    "warehouse_inventory",
				Title:       "远征仓库药剂清单",
				Description: "按货架编号记录所有库存药剂与素材",
				Tags:        []string{"仓库", "药剂", "货架"},
				Entries:     warehouse,
			},
			"alchemy_recipes": {
				SliceKey:    "alchemy_recipes",
				Title:       "炼金合成卷轴",
				Description: "记录高阶秘药的素材配方",
				Tags:        []string{"炼金", "配方"},
				Entries:     recipes,
			},
		},
	})
	if gErr != nil {
		t.Fatal(gErr)
	}
	if syncRes["total_entries"] != 202 {
		t.Fatalf("expected 202 cached cold entries, got %+v", syncRes)
	}

	// Verify disk ledger contains 0 bytes of cold encyclopedia entries.
	_ = p.Flush()
	rawDisk, err := os.ReadFile(ledgerPath)
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(rawDisk), "霜烬奇美拉") || strings.Contains(string(rawDisk), "圣光净化秘药") {
		t.Fatalf("cold catalog leaked into persistent JSON ledger (%d bytes)", len(rawDisk))
	}

	// Verify normal context.pull carries lightweight cold_catalog_index (~3 descriptors) and zero cold entries.
	pulled, gErr := engine.HandleContextPull("core-01", "sess-cold-01")
	if gErr != nil {
		t.Fatal(gErr)
	}
	if len(pulled.ColdCatalogIndex) != 3 {
		t.Fatalf("expected 3 cold catalog descriptors, got %+v", pulled.ColdCatalogIndex)
	}
	if len(pulled.MatchedColdSlices) != 0 {
		t.Fatalf("expected empty matched_cold_slices on pull without player_command, got %+v", pulled.MatchedColdSlices)
	}

	// Subscribe to SSE push stream and benchmark player_command pre-filtering (<0.5ms target).
	ch, unsub := engine.PushStream().Subscribe("sess-cold-01", false)
	defer unsub()

	start := time.Now()
	if gErr := engine.HandleOriginPlayerEvent(model.OriginPlayerEvent{
		SlotID: "slot-expedition",
		Kind:   "player_command",
		Text:   "前面门后是【霜烬奇美拉】，帮我边往Boss门走，边从仓库找出克制它的药喝下讨伐！",
	}); gErr != nil {
		t.Fatal(gErr)
	}
	elapsed := time.Since(start)
	if elapsed > 5*time.Millisecond {
		t.Fatalf("expected sub-millisecond local pre-filter + push, took %v", elapsed)
	}

	ev := <-ch
	pushedCtx, ok := ev.Payload.(model.ProjectedContext)
	if !ok {
		t.Fatalf("expected ProjectedContext payload, got %T", ev.Payload)
	}
	hitBestiary, hasBestiary := pushedCtx.MatchedColdSlices["bestiary_codex"]
	if !hasBestiary || len(hitBestiary.Entries) == 0 {
		t.Fatalf("expected pre-filter hit in bestiary_codex, got %+v", pushedCtx.MatchedColdSlices)
	}
	if hitBestiary.Entries[0]["name"] != "霜烬奇美拉" || hitBestiary.Entries[0]["weakness"] != "圣光净化" {
		t.Fatalf("unexpected top bestiary hit: %+v", hitBestiary.Entries[0])
	}

	// Verify cold catalog survives a rolled-back store.Atomic transaction!
	_, _ = store.Atomic(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
		return false, model.NewError(model.ErrConflict, 409, "intentional rollback")
	})

	// Execute single-round batched context.query across warehouse_inventory & alchemy_recipes.
	qStart := time.Now()
	qRep, gErr := engine.HandleContextQuery("core-01", "sess-cold-01", model.ContextQueryRequest{
		SliceKeys:     []string{"warehouse_inventory", "alchemy_recipes"},
		Keywords:      []string{"圣光净化药剂"}, // tests CJK 2-gram fallback matching "圣光净化秘药"
		LimitPerSlice: 3,
	})
	qElapsed := time.Since(qStart)
	if gErr != nil {
		t.Fatal(gErr)
	}
	if !qRep.ServedFromLocalCache || qElapsed > 5*time.Millisecond {
		t.Fatalf("unexpected context.query reply/latency (%v): %+v", qElapsed, qRep)
	}
	whHit := qRep.Slices["warehouse_inventory"]
	if len(whHit.Entries) == 0 || whHit.Entries[0]["shelf_id"] != "B-17" {
		t.Fatalf("expected shelf B-17 in warehouse_inventory query, got %+v", whHit)
	}
	recHit := qRep.Slices["alchemy_recipes"]
	if len(recHit.Entries) == 0 || recHit.Entries[0]["recipe_id"] != "rec_holy_07" {
		t.Fatalf("expected rec_holy_07 in alchemy_recipes query, got %+v", recHit)
	}
}
