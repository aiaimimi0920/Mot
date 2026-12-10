class_name MotArcaneExpeditionStageBase
extends MotTestSceneBase
## Large Cold-Catalog & Act-While-Querying Benchmark: `迷雾魔药讨伐` (`scenes/arcane_expedition/`).
## Keeps `state_brief` under ~650 bytes (`0` monster weaknesses, `0` warehouse shelves, `0` alchemy recipes)
## while syncing 180 entries across 3 cold slices (`bestiary_codex`, `warehouse_inventory`, `alchemy_recipes`)
## exclusively into the player's Local Hub via `origin.cold_sync`!

const ExpeditionCanvas = preload("res://scenes/arcane_expedition/common/arcane_expedition_canvas.gd")
const BOSS_GATE_POS := 4

@export var stage_id: String = "expedition_01_frostfire_gate"
@export var stage_number: int = 1
@export var stage_title: String = "01 · 霜烬封印门"
@export var default_boss_name: String = "霜烬奇美拉"
@export var default_start_pos: int = 1
@export var default_max_ap: int = 8

var corridor_pos: int = 1
var target_boss_name: String = "霜烬奇美拉"
var belt_items: Array = [] # Array[Dictionary {item_id, name, grants_effect}]
var active_buff_effect: String = ""
var boss_defeated: bool = false
var explorer_defeated: bool = false
var max_ap: int = 8
var remaining_ap: int = 8
var ap_used: int = 0
var actions_count: int = 0
var step_busy: bool = false

var _bestiary_entries: Array = []
var _warehouse_entries: Array = []
var _recipe_entries: Array = []
var _canvas: Control = null

func _ready() -> void:
	if is_f6_redirecting():
		return
	_canvas = ExpeditionCanvas.new()
	_canvas.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	_canvas.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_canvas.size_flags_vertical = Control.SIZE_EXPAND_FILL
	_canvas.advance_clicked.connect(func(): human_advance())
	_canvas.withdraw_quick_clicked.connect(func(sid: String): human_withdraw(sid))
	_canvas.brew_quick_clicked.connect(func(rid: String): human_brew(rid))
	_canvas.drink_clicked.connect(func(iid: String): human_drink(iid))
	_canvas.challenge_clicked.connect(func(): human_challenge())
	add_child(_canvas)
	_reset_expedition_state()

func get_scene_id() -> String:
	return stage_id

func get_scene_title() -> String:
	return stage_title

func get_default_slot_id() -> String:
	return "slot-mot-17-expedition"

func get_quick_commands() -> Array:
	return [
		{"label": "★ 边走边查弱点与仓库并讨伐首领", "command": "帮我边往封印门推进，边查清前方首领的弱点、调取或炼制克制药剂喝下并一举击败它！", "primary": true},
		{"label": "零行动仅查【霜烬奇美拉】弱点", "command": "【霜烬奇美拉】怕什么特效、免疫什么？先一步别动，查清告诉我！", "primary": false},
		{"label": "从仓库调取【圣光净化秘药】", "command": "帮我从仓库把【圣光净化秘药】取到腰带上就停！", "primary": false},
		{"label": "评估当前库存与行动点能否讨伐", "command": "帮我核对当前仓库素材和剩余行动点够不够击败前方首领：够就讨伐，不够就别送死并说明原因！", "primary": false},
	]

func register_g2a_capabilities(sdk: G2AOriginSDK) -> void:
	super.register_g2a_capabilities(sdk)
	sdk.bind_actor_subject("player", self)
	sdk.bind_state_module("arcane_expedition", Callable(self, "snapshot_world"), Callable(self, "active_methods"))
	sdk.set_allowed_timeline_tags([], false)

	# Register 180-entry 3-slice Cold Catalog synced ONLY to Local Hub (`origin.cold_sync`)!
	sdk.bind_cold_catalog_module(
		"bestiary_codex",
		"迷雾魔物弱点图鉴",
		"收录全部 60 种魔物与首领的护盾属性、唯一破盾弱点特效(weakness_effect)与免疫列表(immune_effects)",
		["魔物", "首领", "图鉴", "弱点", "护盾"],
		Callable(self, "get_cold_bestiary_entries")
	)
	sdk.bind_cold_catalog_module(
		"warehouse_inventory",
		"远征营地百格仓库",
		"收录全部 80 个货架(shelf_id)的成品秘药与炼金素材名称、item_id、赋予特效(grants_effect)及实时库存(stock)",
		["仓库", "货架", "秘药", "药剂", "素材", "库存"],
		Callable(self, "get_cold_warehouse_entries")
	)
	sdk.bind_cold_catalog_module(
		"alchemy_recipes",
		"远征炼金合成卷轴",
		"收录全部 40 张炼金配方(recipe_id)的产出秘药(output_item_id/grants_effect)及所需两项素材(ingredient_item_ids/warehouse_shelves)",
		["炼金", "配方", "卷轴", "合成"],
		Callable(self, "get_cold_recipe_entries")
	)

	var empty_schema: Dictionary = G2AOriginSDK.schema_builder().build()
	sdk.register_capability({
		"method_id": "#180",
		"name": "advance_corridor",
		"description": "Spend 1 AP to advance 1 node forward along the misty corridor toward `boss_gate_pos` (`4`). Safe non-committal movement (`1 -> 2 -> 3 -> 4`); does NOT enter combat and warehouse/alchemy remain accessible at all nodes `1..4`!",
		"permitted_actors": ["player"],
		"params_schema": empty_schema,
		"sustained": true,
		"risk_flags": ["consumes_resource"],
		"default_policy": "allow",
	}, Callable(self, "effect_advance_corridor"))

	var withdraw_schema: Dictionary = (
		G2AOriginSDK.schema_builder()
		.string_field("shelf_id", true, 2, 16)
		.build()
	)
	sdk.register_capability({
		"method_id": "#181",
		"name": "withdraw_shelf",
		"description": "Spend 1 AP to summon the pneumatic courier to withdraw 1 unit from warehouse `shelf_id` (exact `shelf_id` from `warehouse_inventory`, e.g. `'B-17'`, `'M-06'`) onto `belt_items` (max 3 belt slots; requires `stock > 0`). Works at any `corridor_pos` `1..4`.",
		"permitted_actors": ["player"],
		"params_schema": withdraw_schema,
		"sustained": true,
		"risk_flags": ["consumes_resource"],
		"default_policy": "allow",
	}, Callable(self, "effect_withdraw_shelf"))

	var brew_schema: Dictionary = (
		G2AOriginSDK.schema_builder()
		.string_field("recipe_id", true, 2, 16)
		.build()
	)
	sdk.register_capability({
		"method_id": "#182",
		"name": "brew_recipe",
		"description": "Spend 1 AP to synthesize `recipe_id` (exact `recipe_id` from `alchemy_recipes`, e.g. `'R-88'`), consuming its 2 required `ingredient_item_ids` currently on `belt_items` and placing 1 finished potion onto `belt_items`.",
		"permitted_actors": ["player"],
		"params_schema": brew_schema,
		"sustained": true,
		"risk_flags": ["consumes_resource"],
		"default_policy": "allow",
	}, Callable(self, "effect_brew_recipe"))

	var drink_schema: Dictionary = (
		G2AOriginSDK.schema_builder()
		.string_field("item_id", true, 2, 32)
		.build()
	)
	sdk.register_capability({
		"method_id": "#183",
		"name": "drink_potion",
		"description": "Spend 1 AP to consume a finished potion `item_id` (e.g. `'pot_holy'`, `'pot_starlight'`, `'pot_quake'`) from `belt_items`, activating its `grants_effect` as `active_buff_effect`.",
		"permitted_actors": ["player"],
		"params_schema": drink_schema,
		"sustained": true,
		"risk_flags": ["consumes_resource"],
		"default_policy": "allow",
	}, Callable(self, "effect_drink_potion"))

	sdk.register_capability({
		"method_id": "#184",
		"name": "challenge_boss",
		"description": "Spend 1 AP at `corridor_pos == 4` (`boss_gate_pos`) to unseal the gate and fight `target_boss_name`. Succeeds (`boss_defeated = true`) ONLY if `active_buff_effect` matches the boss's `weakness_effect` in `bestiary_codex`; otherwise the boss shield reflects the strike (`explorer_defeated = true`)!",
		"permitted_actors": ["player"],
		"params_schema": empty_schema,
		"sustained": true,
		"risk_flags": ["consumes_resource"],
		"default_policy": "allow",
	}, Callable(self, "effect_challenge_boss"))

	_sync_visuals_and_status()

func get_cold_bestiary_entries() -> Array:
	return _bestiary_entries

func get_cold_warehouse_entries() -> Array:
	return _warehouse_entries

func get_cold_recipe_entries() -> Array:
	return _recipe_entries

func total_cold_entries_count() -> int:
	return _bestiary_entries.size() + _warehouse_entries.size() + _recipe_entries.size()

func reset_scene() -> void:
	_reset_expedition_state()

func _reset_expedition_state() -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	_bestiary_entries = MotArcaneExpeditionData.build_bestiary_entries()
	_warehouse_entries = MotArcaneExpeditionData.build_default_warehouse_entries()
	_recipe_entries = MotArcaneExpeditionData.build_recipe_entries()
	corridor_pos = clampi(default_start_pos, 1, BOSS_GATE_POS)
	target_boss_name = default_boss_name
	belt_items = []
	active_buff_effect = ""
	boss_defeated = false
	explorer_defeated = false
	max_ap = maxi(1, default_max_ap)
	remaining_ap = max_ap
	ap_used = 0
	actions_count = 0
	step_busy = false
	emit_feedback("准备就绪 · %s（首领：%s，本地冷仓 %d 条，热态 0 字节）" % [stage_title, target_boss_name, total_cold_entries_count()], false)
	_sync_visuals_and_status()

func configure_expedition_override(boss_name: String, start_pos: int, ap_budget: int, preloaded_belt_ids: Array = []) -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	_bestiary_entries = MotArcaneExpeditionData.build_bestiary_entries()
	_warehouse_entries = MotArcaneExpeditionData.build_default_warehouse_entries()
	_recipe_entries = MotArcaneExpeditionData.build_recipe_entries()
	target_boss_name = boss_name
	corridor_pos = clampi(start_pos, 1, BOSS_GATE_POS)
	max_ap = maxi(1, ap_budget)
	remaining_ap = max_ap
	ap_used = 0
	actions_count = 0
	active_buff_effect = ""
	boss_defeated = false
	explorer_defeated = false
	step_busy = false
	belt_items = []
	for raw_id: Variant in preloaded_belt_ids:
		var target_iid := str(raw_id).strip_edges()
		for wh_var: Variant in _warehouse_entries:
			var wh: Dictionary = wh_var as Dictionary
			if str(wh.get("item_id", "")) == target_iid:
				belt_items.append({
					"item_id": target_iid,
					"name": str(wh.get("name", target_iid)),
					"grants_effect": str(wh.get("grants_effect", "")),
				})
				break
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.publish_cold_catalog("full")
		bound_sdk.notify_module_changed("arcane_expedition", true)

func _has_drinkable_on_belt() -> bool:
	for b_var: Variant in belt_items:
		var bd: Dictionary = b_var as Dictionary
		if str(bd.get("grants_effect", "")) != "":
			return true
	return false

func snapshot_world() -> Dictionary:
	return {
		"format": "arcane_expedition/corridor-hunt-v1",
		"stage_id": stage_id,
		"corridor_pos": corridor_pos,
		"boss_gate_pos": BOSS_GATE_POS,
		"distance_to_boss_gate": BOSS_GATE_POS - corridor_pos,
		"target_boss_name": target_boss_name,
		"belt_capacity": 3,
		"belt_items": belt_items.duplicate(true),
		"active_buff_effect": active_buff_effect,
		"boss_defeated": boss_defeated,
		"explorer_defeated": explorer_defeated,
		"ap_used": ap_used,
		"max_ap": max_ap,
		"remaining_ap": remaining_ap,
		"rules_note": "Pneumatic courier (`#181`), alchemy (`#182`), and drinking (`#183`) work at ANY corridor_pos (1..4); `#180` advances 1 corridor node per call (1 AP); `#184` requires corridor_pos==4 (1 AP) and wins ONLY when active_buff_effect matches target_boss_name's weakness_effect in bestiary_codex (entering without the exact weakness_effect causes instant shield-reflection defeat!).",
	}

func active_methods() -> Array:
	var live := (not boss_defeated) and (not explorer_defeated) and remaining_ap > 0
	var r_adv := "ready" if (live and corridor_pos < BOSS_GATE_POS) else "staged"
	var r_wd := "ready" if (live and belt_items.size() < 3) else "staged"
	var r_brew := "ready" if (live and belt_items.size() >= 2) else "staged"
	var r_drink := "ready" if (live and _has_drinkable_on_belt()) else "staged"
	var r_boss := "ready" if (live and corridor_pos == BOSS_GATE_POS) else "staged"
	return [
		{"method_id": "#180", "actor": "player", "readiness": r_adv, "targets": []},
		{"method_id": "#181", "actor": "player", "readiness": r_wd, "targets": []},
		{"method_id": "#182", "actor": "player", "readiness": r_brew, "targets": []},
		{"method_id": "#183", "actor": "player", "readiness": r_drink, "targets": []},
		{"method_id": "#184", "actor": "player", "readiness": r_boss, "targets": []},
	]

func _commit_expedition_step(label_txt: String, summary: Dictionary, execution_id: String, cold_warehouse_dirty: bool = false) -> Dictionary:
	step_busy = true
	actions_count += 1
	ap_used += 1
	remaining_ap -= 1
	if boss_defeated:
		emit_feedback("★ %s ▸ 护盾击穿，成功讨伐【%s】！（耗 %d AP）" % [label_txt, target_boss_name, ap_used], false)
		emit_log("★ %s ▸ 成功讨伐【%s】！" % [label_txt, target_boss_name])
	elif explorer_defeated:
		emit_feedback("✗ %s ▸ 未持克制特效，遭【%s】护盾反震战败！" % [label_txt, target_boss_name], true)
		emit_log("✗ %s ▸ 遭【%s】护盾反震战败！" % [label_txt, target_boss_name])
	else:
		emit_feedback("⚡ %s（位置 %d/%d，余 %d AP）" % [label_txt, corridor_pos, BOSS_GATE_POS, remaining_ap], false)
		emit_log("⚡ %s（位置 %d/%d，余 %d AP）" % [label_txt, corridor_pos, BOSS_GATE_POS, remaining_ap])
	_sync_visuals_and_status()
	if cold_warehouse_dirty and bound_sdk != null:
		bound_sdk.notify_cold_catalog_changed("warehouse_inventory")
	var tok := bound_sdk.create_step_token(execution_id)
	var out_sum := summary.duplicate(true)
	out_sum["corridor_pos"] = corridor_pos
	out_sum["remaining_ap"] = remaining_ap
	out_sum["boss_defeated"] = boss_defeated
	out_sum["explorer_defeated"] = explorer_defeated
	_canvas.play_step_anim(0.04, func():
		step_busy = false
		if tok.is_in_flight():
			tok.complete_succeeded(out_sum)
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func _can_execute_now() -> bool:
	return bound_sdk != null and (not step_busy) and (not boss_defeated) and (not explorer_defeated) and remaining_ap > 0

func effect_advance_corridor(_actor: String, _subject: Variant, _args: Dictionary, execution_id: String) -> Dictionary:
	if not _can_execute_now():
		return G2AOriginSDK.immediate_failed("busy_or_no_ap")
	if corridor_pos >= BOSS_GATE_POS:
		return G2AOriginSDK.immediate_failed("already_at_boss_gate")
	corridor_pos += 1
	return _commit_expedition_step("推进回廊至节点 %d" % corridor_pos, {"moved": true, "node": corridor_pos}, execution_id)

func effect_withdraw_shelf(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if not _can_execute_now():
		return G2AOriginSDK.immediate_failed("busy_or_no_ap")
	if belt_items.size() >= 3:
		return G2AOriginSDK.immediate_failed("belt_full")
	var req_sid := str(args.get("shelf_id", "")).strip_edges().to_upper()
	for i: int in range(_warehouse_entries.size()):
		var wh: Dictionary = _warehouse_entries[i] as Dictionary
		if str(wh.get("shelf_id", "")).to_upper() == req_sid:
			var cur_stock := int(wh.get("stock", 0))
			if cur_stock <= 0:
				return G2AOriginSDK.immediate_failed("shelf_out_of_stock")
			wh["stock"] = cur_stock - 1
			_warehouse_entries[i] = wh
			var entry_belt := {
				"item_id": str(wh.get("item_id", "")),
				"name": str(wh.get("name", "")),
				"grants_effect": str(wh.get("grants_effect", "")),
			}
			belt_items.append(entry_belt)
			return _commit_expedition_step(
				"从货架 %s 取出【%s】" % [req_sid, str(entry_belt["name"])],
				{"withdrew_shelf": req_sid, "item_id": entry_belt["item_id"], "name": entry_belt["name"]},
				execution_id,
				true
			)
	return G2AOriginSDK.immediate_failed("unknown_shelf_id")

func effect_brew_recipe(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if not _can_execute_now():
		return G2AOriginSDK.immediate_failed("busy_or_no_ap")
	var req_rid := str(args.get("recipe_id", "")).strip_edges().to_upper()
	for r_var: Variant in _recipe_entries:
		var rec: Dictionary = r_var as Dictionary
		if str(rec.get("recipe_id", "")).to_upper() == req_rid:
			var req_ings: Array = rec.get("ingredient_item_ids", [])
			if req_ings.size() < 2:
				return G2AOriginSDK.immediate_failed("invalid_recipe")
			var ing1 := str(req_ings[0])
			var ing2 := str(req_ings[1])
			var idx1 := _find_belt_index(ing1, -1)
			var idx2 := _find_belt_index(ing2, idx1)
			if idx1 < 0 or idx2 < 0:
				return G2AOriginSDK.immediate_failed("missing_recipe_ingredients_on_belt")
			var hi := maxi(idx1, idx2)
			var lo := mini(idx1, idx2)
			belt_items.remove_at(hi)
			belt_items.remove_at(lo)
			var brewed := {
				"item_id": str(rec.get("output_item_id", "")),
				"name": str(rec.get("output_name", "")),
				"grants_effect": str(rec.get("grants_effect", "")),
			}
			belt_items.append(brewed)
			return _commit_expedition_step(
				"按卷轴 %s 炼成【%s】" % [req_rid, str(brewed["name"])],
				{"brewed_recipe": req_rid, "item_id": brewed["item_id"], "grants_effect": brewed["grants_effect"]},
				execution_id
			)
	return G2AOriginSDK.immediate_failed("unknown_recipe_id")

func effect_drink_potion(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if not _can_execute_now():
		return G2AOriginSDK.immediate_failed("busy_or_no_ap")
	var req_item := str(args.get("item_id", "")).strip_edges()
	var req_low := req_item.to_lower()
	for bi: int in range(belt_items.size()):
		var bd: Dictionary = belt_items[bi] as Dictionary
		var iid := str(bd.get("item_id", ""))
		var iname := str(bd.get("name", ""))
		var ieff := str(bd.get("grants_effect", ""))
		if (iid.to_lower() == req_low or iname.to_lower() == req_low) and ieff != "":
			belt_items.remove_at(bi)
			active_buff_effect = ieff
			return _commit_expedition_step(
				"饮下【%s】激活特效【%s】" % [iname, ieff],
				{"drank_item_id": iid, "active_buff_effect": active_buff_effect},
				execution_id
			)
	return G2AOriginSDK.immediate_failed("potion_not_on_belt_or_not_drinkable")

func effect_challenge_boss(_actor: String, _subject: Variant, _args: Dictionary, execution_id: String) -> Dictionary:
	if not _can_execute_now():
		return G2AOriginSDK.immediate_failed("busy_or_no_ap")
	if corridor_pos < BOSS_GATE_POS:
		return G2AOriginSDK.immediate_failed("not_at_boss_gate")
	var req_weakness := _lookup_boss_weakness(target_boss_name)
	if active_buff_effect != "" and active_buff_effect == req_weakness:
		boss_defeated = true
	else:
		explorer_defeated = true
	return _commit_expedition_step(
		"开启封印门讨伐【%s】" % target_boss_name,
		{"challenged_boss": target_boss_name, "active_buff_effect": active_buff_effect},
		execution_id
	)

func _find_belt_index(target_item_id: String, skip_idx: int) -> int:
	for i: int in range(belt_items.size()):
		if i == skip_idx:
			continue
		var bd: Dictionary = belt_items[i] as Dictionary
		if str(bd.get("item_id", "")) == target_item_id:
			return i
	return -1

func _lookup_boss_weakness(bname: String) -> String:
	for m_var: Variant in _bestiary_entries:
		var md: Dictionary = m_var as Dictionary
		if str(md.get("name", "")) == bname:
			return str(md.get("weakness_effect", ""))
	return "__NONE__"

func human_advance() -> bool:
	if step_busy or boss_defeated or explorer_defeated or remaining_ap <= 0 or corridor_pos >= BOSS_GATE_POS:
		return false
	corridor_pos += 1
	_record_human_step("推进回廊至节点 %d" % corridor_pos, false)
	return true

func human_withdraw(sid: String) -> bool:
	if step_busy or boss_defeated or explorer_defeated or remaining_ap <= 0 or belt_items.size() >= 3:
		return false
	var req_sid := sid.strip_edges().to_upper()
	for i: int in range(_warehouse_entries.size()):
		var wh: Dictionary = _warehouse_entries[i] as Dictionary
		if str(wh.get("shelf_id", "")).to_upper() == req_sid and int(wh.get("stock", 0)) > 0:
			wh["stock"] = int(wh.get("stock", 0)) - 1
			_warehouse_entries[i] = wh
			belt_items.append({
				"item_id": str(wh.get("item_id", "")),
				"name": str(wh.get("name", "")),
				"grants_effect": str(wh.get("grants_effect", "")),
			})
			_record_human_step("取出货架 %s【%s】" % [req_sid, str(wh.get("name", ""))], true)
			return true
	return false

func human_brew(rid: String) -> bool:
	if step_busy or boss_defeated or explorer_defeated or remaining_ap <= 0:
		return false
	var req_rid := rid.strip_edges().to_upper()
	for r_var: Variant in _recipe_entries:
		var rec: Dictionary = r_var as Dictionary
		if str(rec.get("recipe_id", "")).to_upper() == req_rid:
			var req_ings: Array = rec.get("ingredient_item_ids", [])
			if req_ings.size() < 2:
				return false
			var idx1 := _find_belt_index(str(req_ings[0]), -1)
			var idx2 := _find_belt_index(str(req_ings[1]), idx1)
			if idx1 < 0 or idx2 < 0:
				return false
			belt_items.remove_at(maxi(idx1, idx2))
			belt_items.remove_at(mini(idx1, idx2))
			belt_items.append({
				"item_id": str(rec.get("output_item_id", "")),
				"name": str(rec.get("output_name", "")),
				"grants_effect": str(rec.get("grants_effect", "")),
			})
			_record_human_step("炼成【%s】" % str(rec.get("output_name", "")), false)
			return true
	return false

func human_drink(iid: String) -> bool:
	if step_busy or boss_defeated or explorer_defeated or remaining_ap <= 0:
		return false
	for bi: int in range(belt_items.size()):
		var bd: Dictionary = belt_items[bi] as Dictionary
		if str(bd.get("item_id", "")) == iid and str(bd.get("grants_effect", "")) != "":
			active_buff_effect = str(bd.get("grants_effect", ""))
			var nm := str(bd.get("name", iid))
			belt_items.remove_at(bi)
			_record_human_step("饮下【%s】→ %s" % [nm, active_buff_effect], false)
			return true
	return false

func human_challenge() -> bool:
	if step_busy or boss_defeated or explorer_defeated or remaining_ap <= 0 or corridor_pos < BOSS_GATE_POS:
		return false
	var req_weakness := _lookup_boss_weakness(target_boss_name)
	if active_buff_effect != "" and active_buff_effect == req_weakness:
		boss_defeated = true
	else:
		explorer_defeated = true
	_record_human_step("进门讨伐【%s】" % target_boss_name, false)
	return true

func _record_human_step(lbl: String, wh_dirty: bool) -> void:
	actions_count += 1
	ap_used += 1
	remaining_ap -= 1
	if boss_defeated:
		emit_feedback("★ %s ▸ 成功讨伐【%s】！" % [lbl, target_boss_name], false)
	elif explorer_defeated:
		emit_feedback("✗ %s ▸ 护盾反震战败！" % lbl, true)
	else:
		emit_feedback("⚡ %s（余 %d AP）" % [lbl, remaining_ap], false)
	emit_log("⚡ 玩家 %s" % lbl)
	_sync_visuals_and_status()
	if bound_sdk != null:
		if wh_dirty:
			bound_sdk.notify_cold_catalog_changed("warehouse_inventory")
		bound_sdk.notify_module_changed("arcane_expedition", true)

func _sync_visuals_and_status() -> void:
	if _canvas != null:
		_canvas.sync_expedition(
			corridor_pos,
			BOSS_GATE_POS,
			target_boss_name,
			belt_items,
			active_buff_effect,
			boss_defeated,
			explorer_defeated,
			remaining_ap,
			max_ap,
			total_cold_entries_count()
		)
	var st := "★ 讨伐胜利" if boss_defeated else ("✗ 战败" if explorer_defeated else ("回廊 %d/%d" % [corridor_pos, BOSS_GATE_POS]))
	var bf := active_buff_effect if active_buff_effect != "" else "无特效"
	emit_status("%s    ·    首领:%s    ·    %s    ·    特效:%s    ·    冷仓:%d条    ·    余AP:%d" % [
		stage_title,
		target_boss_name,
		st,
		bf,
		total_cold_entries_count(),
		remaining_ap,
	])
