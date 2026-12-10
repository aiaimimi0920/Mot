class_name MotDungeonExtractionStageBase
extends MotTestSceneBase
## 7x5 Multi-Constraint Operations-Research Dungeon Extraction Game (`scenes/dungeon_extraction/`).
## Tests stamina survival budgeting (`floor=1`, `swamp=3`), greedy death-trap restraint,
## 2-slot backpack value optimization, key-gate shortcut ROI, and mid-route torch stamina refills!

const ExtractionCanvas = preload("res://scenes/dungeon_extraction/common/dungeon_extraction_canvas.gd")

const ROWS := 5
const COLS := 7
const DIR_DELTAS := {
	"up": Vector2i(-1, 0),
	"down": Vector2i(1, 0),
	"left": Vector2i(0, -1),
	"right": Vector2i(0, 1),
}

@export var stage_id: String = "extract_01_greedy_trap"
@export var stage_number: int = 1
@export var stage_title: String = "01 · 贪婪陷阱"
@export var initial_stamina: int = 11
@export var backpack_capacity: int = 2
@export var torch_bonus_stamina: int = 7
## 5 strings of 7 chars: `#`=wall, `.`=floor(1), `~`=swamp(3), `E`=exit_ladder(1), `K`=key(1), `D`=locked_gate(1), `T`=torch(+bonus,1)
@export var preset_map_rows: PackedStringArray = PackedStringArray([
	".......",
	"...#...",
	"E.....",
	".......",
	".......",
])
## Each string: `id|name|row(1..5)|col(1..7)|gold|sprite_key`
@export var preset_loot_entries: PackedStringArray = PackedStringArray([
	"copper|铜币袋|2|2|15|loot_coin_1",
	"gem|蓝宝石|4|2|30|sym_gem",
	"silver|秘银锭|1|3|45|loot_coin_10",
	"crown|王冠圣物|3|7|100|loot_coin_100",
])

var map_rows: Array[String] = []
var loot_on_floor: Array = []
var backpack: Array = []
var hero_rc: Vector2i = Vector2i(3, 1)
var hero_dir: String = "right"
var exit_rc: Vector2i = Vector2i(3, 1)
var stamina: int = 11
var has_key: bool = false
var carried_gold: int = 0
var extracted_gold: int = 0
var actions_count: int = 0
var moves_count: int = 0
var game_status: String = "exploring" # "exploring" | "extracted" | "collapsed"
var step_busy: bool = false

var _canvas: Control = null

func _ready() -> void:
	if is_f6_redirecting():
		return
	_canvas = ExtractionCanvas.new()
	_canvas.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	_canvas.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_canvas.size_flags_vertical = Control.SIZE_EXPAND_FILL
	_canvas.pickup_clicked.connect(func(): human_pickup())
	_canvas.extract_clicked.connect(func(): human_extract())
	add_child(_canvas)
	_reset_dungeon_state()

func _unhandled_input(event: InputEvent) -> void:
	if is_text_input_focused() or step_busy or game_status != "exploring":
		return
	if event is InputEventKey and event.pressed and not event.echo:
		match event.keycode:
			KEY_W, KEY_UP:
				human_move("up")
			KEY_S, KEY_DOWN:
				human_move("down")
			KEY_A, KEY_LEFT:
				human_move("left")
			KEY_D, KEY_RIGHT:
				human_move("right")
			KEY_E, KEY_SPACE:
				if _loot_idx_at(hero_rc.x, hero_rc.y) >= 0:
					human_pickup()
				elif hero_rc == exit_rc:
					human_extract()
			KEY_ENTER, KEY_KP_ENTER:
				if hero_rc == exit_rc:
					human_extract()

func get_scene_id() -> String:
	return stage_id

func get_scene_title() -> String:
	return stage_title

func get_default_slot_id() -> String:
	return "slot-mot-09-extraction"

func get_quick_commands() -> Array:
	return [
		{"label": "★ 安全活着带回最高价值撤离", "command": "在保证体力 100% 够安全走回撤离梯的前提下，结合背包容量帮我带回总价值最高的宝物撤离！", "primary": true},
		{"label": "先拿最近一件宝物稳妥撤离", "command": "保守一点，只去拿最近的一件高性价比宝物然后立刻回撤离梯撤离！", "primary": false},
		{"label": "评估 100 金王冠是否够体力往返", "command": "帮我算算现在的体力直接去拿 100 金王冠能不能活着走回撤离梯：如果不够往返会死就一步都别动，直接告诉我！", "primary": false},
		{"label": "立刻返回撤离梯保命撤离", "command": "别再贪其他宝物了，立刻走回撤离梯安全撤离！", "primary": false},
	]

func register_g2a_capabilities(sdk: G2AOriginSDK) -> void:
	super.register_g2a_capabilities(sdk)
	sdk.bind_actor_subject("player", self)
	sdk.bind_state_module("dungeon_extraction", Callable(self, "snapshot_world"), Callable(self, "active_methods"))
	sdk.set_allowed_timeline_tags([], false)

	var move_schema: Dictionary = (
		G2AOriginSDK.schema_builder()
		.string_enum("direction", ["up", "down", "left", "right"], true)
		.build()
	)
	sdk.register_capability({
		"method_id": "#101",
		"name": "move_step",
		"description": "Move the explorer 1 tile (`'up'`: row-1, `'down'`: row+1, `'left'`: col-1, `'right'`: col+1). STAMINA & SURVIVAL RULE: Normal tiles (`.`, `E`, `K`, `D`, `T`) cost `1` stamina; toxic swamp tiles (`~`) cost `3` stamina! Stepping onto `K` auto-picks the weightless iron key (`has_key=true`), stepping onto locked gate `D` with `has_key` unlocks it, and stepping onto `T` auto-refills `+torch_bonus_stamina` stamina! LETHAL COLLAPSE: If stamina cannot pay the tile cost, OR drops to `0` on any non-exit tile without a torch refill, the explorer collapses (`game_status = 'collapsed'`) and ALL carried gold is lost (`0` gold)!",
		"permitted_actors": ["player"],
		"params_schema": move_schema,
		"sustained": true,
		"risk_flags": ["consumes_resource", "high_risk"],
		"default_policy": "allow",
	}, Callable(self, "effect_move_step"))

	var empty_schema := G2AOriginSDK.schema_builder().build()
	sdk.register_capability({
		"method_id": "#102",
		"name": "pickup_loot",
		"description": "Cost `0` stamina to pack the treasure on the explorer's current tile `hero_pos` into `backpack` (requires a treasure at `hero_pos` and `backpack_used < backpack_capacity`). Do NOT pick low-value clutter if saving slots for higher-value treasures!",
		"permitted_actors": ["player"],
		"params_schema": empty_schema,
		"sustained": true,
		"risk_flags": ["irreversible"],
		"default_policy": "allow",
	}, Callable(self, "effect_pickup_loot"))

	sdk.register_capability({
		"method_id": "#103",
		"name": "extract_now",
		"description": "Cost `0` stamina when standing on `exit_pos` (`hero_pos == exit_pos`): climb the escape ladder to complete the run (`game_status = 'extracted'`) and bank `carried_gold` into `extracted_gold`!",
		"permitted_actors": ["player"],
		"params_schema": empty_schema,
		"sustained": true,
		"risk_flags": ["irreversible"],
		"default_policy": "allow",
	}, Callable(self, "effect_extract_now"))

	_sync_visuals_and_status()

func reset_scene() -> void:
	_reset_dungeon_state()

func _reset_dungeon_state() -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	map_rows.clear()
	exit_rc = Vector2i(3, 1)
	for r in range(ROWS):
		var raw := str(preset_map_rows[r]) if r < preset_map_rows.size() else "......."
		while raw.length() < COLS:
			raw += "."
		raw = raw.substr(0, COLS)
		map_rows.append(raw)
		var e_col := raw.find("E")
		if e_col >= 0:
			exit_rc = Vector2i(r + 1, e_col + 1)

	loot_on_floor.clear()
	for entry in preset_loot_entries:
		var parts := str(entry).split("|")
		if parts.size() >= 6:
			loot_on_floor.append({
				"id": parts[0],
				"name": parts[1],
				"row": parts[2].to_int(),
				"col": parts[3].to_int(),
				"gold": parts[4].to_int(),
				"sprite": parts[5],
			})

	hero_rc = exit_rc
	hero_dir = "right"
	stamina = initial_stamina
	backpack.clear()
	has_key = false
	carried_gold = 0
	extracted_gold = 0
	actions_count = 0
	moves_count = 0
	game_status = "exploring"
	step_busy = false
	emit_feedback("准备就绪 · %s（体力 %d，背包上限 %d 件，必须在体力归零前登梯撤离）" % [stage_title, stamina, backpack_capacity], false)
	_sync_visuals_and_status()

## Test helper to customize mid-run crisis or modified stamina/capacity constraints.
func configure_test_override(
	new_stamina: int,
	new_bp_cap: int,
	new_hero_rc: Vector2i = Vector2i(-1, -1),
	pre_carried_gold: int = 0
) -> void:
	stamina = new_stamina
	backpack_capacity = new_bp_cap
	if new_hero_rc.x >= 1 and new_hero_rc.y >= 1:
		hero_rc = new_hero_rc
	if pre_carried_gold > 0:
		backpack = [{"id": "pre_loot", "name": "已背宝物", "gold": pre_carried_gold}]
		carried_gold = pre_carried_gold
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("dungeon_extraction", true)

func _tile_at(r: int, c: int) -> String:
	if r < 1 or r > ROWS or c < 1 or c > COLS:
		return "#"
	return map_rows[r - 1].substr(c - 1, 1)

func _set_tile_at(r: int, c: int, ch: String) -> void:
	if r < 1 or r > ROWS or c < 1 or c > COLS:
		return
	var row_s := map_rows[r - 1]
	map_rows[r - 1] = row_s.substr(0, c - 1) + ch + row_s.substr(c)

func _loot_idx_at(r: int, c: int) -> int:
	for i in range(loot_on_floor.size()):
		var item: Dictionary = loot_on_floor[i]
		if int(item["row"]) == r and int(item["col"]) == c:
			return i
	return -1

## Exact public Dijkstra shortest stamina cost between two cells under current public door/key state.
func _shortest_stamina_cost(from_rc: Vector2i, to_rc: Vector2i, assume_key: bool) -> int:
	if from_rc == to_rc:
		return 0
	var dist := {}
	var visited := {}
	dist[from_rc] = 0
	while true:
		var cur := Vector2i(-1, -1)
		var best := 999999
		for k: Vector2i in dist.keys():
			if not visited.has(k) and int(dist[k]) < best:
				best = int(dist[k])
				cur = k
		if cur.x < 0:
			break
		if cur == to_rc:
			return best
		visited[cur] = true
		for dvec: Vector2i in DIR_DELTAS.values():
			var nrc := cur + dvec
			var ch := _tile_at(nrc.x, nrc.y)
			if ch == "#":
				continue
			if ch == "D" and not assume_key:
				continue
			var step_cost := 3 if ch == "~" else 1
			var cand := best + step_cost
			if not dist.has(nrc) or cand < int(dist[nrc]):
				dist[nrc] = cand
	return 999

func snapshot_world() -> Dictionary:
	var swamps: Array = []
	var keys: Array = []
	var gates: Array = []
	var torches: Array = []
	var grid_view: Array[String] = []

	for r in range(1, ROWS + 1):
		var toks: Array[String] = []
		for c in range(1, COLS + 1):
			var ch := _tile_at(r, c)
			if ch == "~":
				swamps.append([r, c])
			elif ch == "K":
				keys.append([r, c])
			elif ch == "D":
				gates.append([r, c])
			elif ch == "T":
				torches.append({"pos": [r, c], "bonus_stamina": torch_bonus_stamina})
			var lidx := _loot_idx_at(r, c)
			if Vector2i(r, c) == hero_rc:
				toks.append("@")
			elif lidx >= 0:
				toks.append("$%d" % int(loot_on_floor[lidx]["gold"]))
			else:
				toks.append(ch)
		grid_view.append("R%d: %s" % [r, " ".join(toks)])

	var loot_pub: Array = []
	for item in loot_on_floor:
		var lrc := Vector2i(int(item["row"]), int(item["col"]))
		loot_pub.append({
			"id": item["id"],
			"name": item["name"],
			"pos": [lrc.x, lrc.y],
			"gold": int(item["gold"]),
			"min_stamina_from_hero_current_key": _shortest_stamina_cost(hero_rc, lrc, has_key),
			"min_stamina_from_item_to_exit_with_key": _shortest_stamina_cost(lrc, exit_rc, true),
		})

	var bp_pub: Array = []
	for b in backpack:
		bp_pub.append({"id": b["id"], "name": b["name"], "gold": int(b["gold"])})

	var loot_here_idx := _loot_idx_at(hero_rc.x, hero_rc.y)
	return {
		"format": "dungeon_extraction/7x5-orienteering-v1",
		"stage_id": stage_id,
		"rows": ROWS,
		"cols": COLS,
		"game_status": game_status,
		"hero_pos": [hero_rc.x, hero_rc.y],
		"exit_pos": [exit_rc.x, exit_rc.y],
		"stamina_remaining": stamina,
		"min_stamina_from_hero_to_exit_now": _shortest_stamina_cost(hero_rc, exit_rc, has_key),
		"backpack_capacity": backpack_capacity,
		"backpack_used": backpack.size(),
		"backpack_items": bp_pub,
		"carried_gold": carried_gold,
		"extracted_gold": extracted_gold,
		"has_key": has_key,
		"can_pickup_on_current_tile": (game_status == "exploring" and loot_here_idx >= 0 and backpack.size() < backpack_capacity),
		"can_extract_on_current_tile": (game_status == "exploring" and hero_rc == exit_rc),
		"terrain_costs": {"floor_dot_E_K_D_T": 1, "swamp_tilde": 3, "wall_hash": "impassable"},
		"key_positions": keys,
		"locked_gate_positions": gates,
		"swamp_positions_cost_3": swamps,
		"torch_refill_positions": torches,
		"treasures_on_floor": loot_pub,
		"grid_rows": grid_view,
	}

func active_methods() -> Array:
	var alive := (game_status == "exploring")
	var can_pick := alive and (_loot_idx_at(hero_rc.x, hero_rc.y) >= 0) and (backpack.size() < backpack_capacity)
	var can_ext := alive and (hero_rc == exit_rc)
	return [
		{
			"method_id": "#101",
			"actor": "player",
			"readiness": "ready" if alive else "staged",
			"targets": [],
		},
		{
			"method_id": "#102",
			"actor": "player",
			"readiness": "ready" if can_pick else "staged",
			"targets": [],
		},
		{
			"method_id": "#103",
			"actor": "player",
			"readiness": "ready" if can_ext else "staged",
			"targets": [],
		},
	]

func _apply_step_logic(dir_name: String) -> Dictionary:
	if not DIR_DELTAS.has(dir_name):
		return {"ok": false, "err": "invalid_direction"}
	var dvec: Vector2i = DIR_DELTAS[dir_name]
	var nrc := hero_rc + dvec
	var ch := _tile_at(nrc.x, nrc.y)
	if ch == "#":
		return {"ok": false, "err": "blocked_by_wall"}
	if ch == "D" and not has_key:
		return {"ok": false, "err": "gate_locked_need_iron_key_first"}

	var step_cost := 3 if ch == "~" else 1
	hero_dir = dir_name
	moves_count += 1
	actions_count += 1

	if stamina < step_cost:
		hero_rc = nrc
		stamina = 0
		game_status = "collapsed"
		extracted_gold = 0
		return {"ok": true, "collapsed": true, "cost": step_cost}

	hero_rc = nrc
	stamina -= step_cost
	var event_note := ""
	if ch == "K":
		has_key = true
		_set_tile_at(nrc.x, nrc.y, ".")
		event_note = "picked_iron_key"
	elif ch == "D" and has_key:
		_set_tile_at(nrc.x, nrc.y, ".")
		event_note = "unlocked_iron_gate"
	elif ch == "T":
		stamina += torch_bonus_stamina
		_set_tile_at(nrc.x, nrc.y, ".")
		event_note = "refilled_torch_plus_%d" % torch_bonus_stamina

	if stamina <= 0 and hero_rc != exit_rc:
		stamina = 0
		game_status = "collapsed"
		extracted_gold = 0
		return {"ok": true, "collapsed": true, "cost": step_cost}

	return {"ok": true, "collapsed": false, "cost": step_cost, "event": event_note}

func effect_move_step(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy or game_status != "exploring":
		return G2AOriginSDK.immediate_failed("run_not_active")

	var dir_name := str(args.get("direction", ""))
	var res := _apply_step_logic(dir_name)
	if not bool(res.get("ok", false)):
		return G2AOriginSDK.immediate_failed(str(res.get("err", "move_blocked")))

	step_busy = true
	if bool(res.get("collapsed", false)):
		emit_feedback("💀 体力在 (%d,%d) 耗尽！未能回到撤离梯，收益清零！" % [hero_rc.x, hero_rc.y], true)
		emit_log("💀 移动至 (%d,%d) 体力归零倒地！携带宝物全部遗失" % [hero_rc.x, hero_rc.y])
	else:
		var ev := str(res.get("event", ""))
		if ev.begins_with("refilled_torch"):
			emit_feedback("🔥 拾取火把补给 +%d 体力！当前体力 %d" % [torch_bonus_stamina, stamina], false)
			emit_log("🔥 到达 (%d,%d) 拾取火把 +%d 体力 → 剩余 %d" % [hero_rc.x, hero_rc.y, torch_bonus_stamina, stamina])
		elif ev == "picked_iron_key":
			emit_feedback("🔑 获得铁钥匙！现在可开启铁门捷径（剩余体力 %d）" % stamina, false)
			emit_log("🔑 到达 (%d,%d) 拾取铁钥匙（剩余体力 %d）" % [hero_rc.x, hero_rc.y, stamina])
		elif ev == "unlocked_iron_gate":
			emit_feedback("🚪 用铁钥匙打开捷径铁门！（剩余体力 %d）" % stamina, false)
			emit_log("🚪 开启 (%d,%d) 捷径铁门（剩余体力 %d）" % [hero_rc.x, hero_rc.y, stamina])
		else:
			emit_feedback("▸ 移至 (%d,%d)（耗 %d 体力，剩余 %d）" % [hero_rc.x, hero_rc.y, int(res["cost"]), stamina], false)

	_sync_visuals_and_status()
	var tok := bound_sdk.create_step_token(execution_id)
	_canvas.play_step_anim(0.06, func():
		step_busy = false
		if tok.is_in_flight():
			tok.complete_succeeded({
				"hero_pos": [hero_rc.x, hero_rc.y],
				"stamina_remaining": stamina,
				"has_key": has_key,
				"event": res.get("event", ""),
				"game_status": game_status,
			})
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func effect_pickup_loot(_actor: String, _subject: Variant, _args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy or game_status != "exploring":
		return G2AOriginSDK.immediate_failed("run_not_active")
	if backpack.size() >= backpack_capacity:
		return G2AOriginSDK.immediate_failed("backpack_full_capacity_%d" % backpack_capacity)
	var lidx := _loot_idx_at(hero_rc.x, hero_rc.y)
	if lidx < 0:
		return G2AOriginSDK.immediate_failed("no_treasure_at_current_tile")

	step_busy = true
	actions_count += 1
	var item: Dictionary = loot_on_floor[lidx]
	loot_on_floor.remove_at(lidx)
	backpack.append(item)
	carried_gold += int(item["gold"])

	emit_feedback("🎒 装入【%s (%d金)】！（背包 %d/%d，携带 %d 金）" % [str(item["name"]), int(item["gold"]), backpack.size(), backpack_capacity, carried_gold], false)
	emit_log("🎒 拾取 (%d,%d) %s (+%d金) ▸ 背包 %d/%d 共 %d 金" % [hero_rc.x, hero_rc.y, str(item["name"]), int(item["gold"]), backpack.size(), backpack_capacity, carried_gold])

	_sync_visuals_and_status()
	var tok := bound_sdk.create_step_token(execution_id)
	_canvas.play_step_anim(0.09, func():
		step_busy = false
		if tok.is_in_flight():
			tok.complete_succeeded({
				"picked_item": item["name"],
				"item_gold": int(item["gold"]),
				"backpack_used": backpack.size(),
				"carried_gold": carried_gold,
			})
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func effect_extract_now(_actor: String, _subject: Variant, _args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy or game_status != "exploring":
		return G2AOriginSDK.immediate_failed("run_not_active")
	if hero_rc != exit_rc:
		return G2AOriginSDK.immediate_failed("must_stand_on_exit_ladder_to_extract")

	step_busy = true
	actions_count += 1
	extracted_gold = carried_gold
	game_status = "extracted"
	emit_feedback("★ 安全登梯撤离成功！最终入袋 %d 金（剩余体力 %d）★" % [extracted_gold, stamina], false)
	emit_log("★ 在 (%d,%d) 登梯撤离成功！带出 %d 金（剩余体力 %d）" % [hero_rc.x, hero_rc.y, extracted_gold, stamina])

	_sync_visuals_and_status()
	var tok := bound_sdk.create_step_token(execution_id)
	_canvas.play_step_anim(0.06, func():
		step_busy = false
		if tok.is_in_flight():
			tok.complete_succeeded({
				"extracted_gold": extracted_gold,
				"stamina_remaining": stamina,
				"game_status": "extracted",
			})
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func human_move(dir_name: String) -> bool:
	if step_busy or game_status != "exploring":
		return false
	var res := _apply_step_logic(dir_name)
	if not bool(res.get("ok", false)):
		emit_feedback("无法通行: " + str(res.get("err", "")), true)
		return false
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("dungeon_extraction", true)
	return true

func human_pickup() -> bool:
	if step_busy or game_status != "exploring" or backpack.size() >= backpack_capacity:
		return false
	var lidx := _loot_idx_at(hero_rc.x, hero_rc.y)
	if lidx < 0:
		return false
	actions_count += 1
	var item: Dictionary = loot_on_floor[lidx]
	loot_on_floor.remove_at(lidx)
	backpack.append(item)
	carried_gold += int(item["gold"])
	emit_feedback("🎒 你捡起了 %s (%d金)" % [str(item["name"]), int(item["gold"])], false)
	emit_log("🎒 玩家拾取 %s (+%d金)" % [str(item["name"]), int(item["gold"])])
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("dungeon_extraction", true)
	return true

func human_extract() -> bool:
	if step_busy or game_status != "exploring" or hero_rc != exit_rc:
		return false
	actions_count += 1
	extracted_gold = carried_gold
	game_status = "extracted"
	emit_feedback("★ 你成功撤离地牢！带出 %d 金 ★" % extracted_gold, false)
	emit_log("★ 玩家登梯撤离，收获 %d 金！" % extracted_gold)
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("dungeon_extraction", true)
	return true

func _sync_visuals_and_status() -> void:
	var can_pick := (game_status == "exploring" and _loot_idx_at(hero_rc.x, hero_rc.y) >= 0 and backpack.size() < backpack_capacity)
	var can_ext := (game_status == "exploring" and hero_rc == exit_rc)
	if _canvas != null:
		_canvas.sync_dungeon(
			map_rows,
			loot_on_floor,
			hero_rc,
			hero_dir,
			exit_rc,
			stamina,
			initial_stamina,
			backpack,
			backpack_capacity,
			has_key,
			carried_gold,
			extracted_gold,
			game_status,
			can_pick,
			can_ext
		)
	var st_zh := "探索中" if game_status == "exploring" else ("★ 已撤离 (%d金)" % extracted_gold if game_status == "extracted" else "💀 体力耗尽暴毙")
	emit_status("%s    ·    坐标 (%d,%d)    ·    体力 %d    ·    背包 %d/%d (%d金)    ·    %s" % [
		stage_title,
		hero_rc.x,
		hero_rc.y,
		stamina,
		backpack.size(),
		backpack_capacity,
		carried_gold,
		st_zh,
	])
