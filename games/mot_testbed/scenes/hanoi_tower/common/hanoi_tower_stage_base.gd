class_name MotHanoiTowerStageBase
extends MotTestSceneBase
## Classic Recursive Subgoal Decomposition Game: Tower of Hanoi (`scenes/hanoi_tower/`).
## Tests multi-step auxiliary-peg staging (3-disk 7-step & 4-disk 15-step across multi-batch streaming),
## scrambled mid-game shortest-path rescue, partial sub-tower staging, and 2^n - 1 budget lower-bound proof!

const HanoiCanvas = preload("res://scenes/hanoi_tower/common/hanoi_tower_canvas.gd")

@export var stage_id: String = "hanoi_01_three_rings"
@export var stage_number: int = 1
@export var stage_title: String = "01 · 三环初试"
@export var default_num_disks: int = 3
@export var default_target_peg: int = 3
@export var default_max_moves: int = 12
@export var initial_pegs_json: String = "{\"1\":[3,2,1],\"2\":[],\"3\":[]}"

var num_disks: int = 3
var target_peg: int = 3
var max_moves: int = 12
var remaining_moves: int = 12
var moves_used: int = 0
var actions_count: int = 0
var pegs: Dictionary = {1: [3, 2, 1], 2: [], 3: []} # peg_id (1..3) -> Array[int] bottom-to-top
var move_history: Array = []
var step_busy: bool = false

var _canvas: Control = null

func _ready() -> void:
	if is_f6_redirecting():
		return
	_canvas = HanoiCanvas.new()
	_canvas.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	_canvas.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_canvas.size_flags_vertical = Control.SIZE_EXPAND_FILL
	_canvas.move_disk_requested.connect(func(fp: int, tp: int): human_move_disk(fp, tp))
	add_child(_canvas)
	_reset_hanoi_state()

func get_scene_id() -> String:
	return stage_id

func get_scene_title() -> String:
	return stage_title

func get_default_slot_id() -> String:
	return "slot-mot-12-hanoi"

func get_quick_commands() -> Array:
	return [
		{"label": "★ 最少步数将整座塔移至 3号目标柱", "command": "请在剩余步数额度内，帮我用最少步数把所有圆环完整移到 3号目标柱！", "primary": true},
		{"label": "先把上方小环暂存到 2号中转柱", "command": "先只帮我把最上面的 1号和 2号圆环整齐移到 2号中转柱上，露出底环就停！", "primary": false},
		{"label": "从当前残局用最少步救场归位", "command": "帮我从当前柱面残局出发，用最少步数把所有圆环全部归位到 3号柱！", "primary": false},
		{"label": "评估剩余步数是否足够移完", "command": "帮我算算在当前剩余步数内能不能把整座塔移到 3号柱：够就移完，不够就一步别动告诉我最少差几步！", "primary": false},
	]

func register_g2a_capabilities(sdk: G2AOriginSDK) -> void:
	super.register_g2a_capabilities(sdk)
	sdk.bind_actor_subject("player", self)
	sdk.bind_state_module("hanoi_tower", Callable(self, "snapshot_world"), Callable(self, "active_methods"))
	sdk.set_allowed_timeline_tags([], false)

	var move_schema: Dictionary = (
		G2AOriginSDK.schema_builder()
		.integer_field("from_peg", true, true, 1, 3)
		.integer_field("to_peg", true, true, 1, 3)
		.build()
	)
	sdk.register_capability({
		"method_id": "#130",
		"name": "move_disk",
		"description": "Spend 1 move from `remaining_moves` to transfer the single TOPMOST disk of `from_peg` (`1..3`) onto `to_peg` (`1..3`, `to_peg != from_peg`). STRICT HANOI ORDER RULE: Disk `1` is the smallest and `num_disks` is the largest; `from_peg` must not be empty, and `to_peg` must either be empty OR have a top disk STRICTLY LARGER than the moving disk (`moving_disk < top_disk_of_to_peg`).",
		"permitted_actors": ["player"],
		"params_schema": move_schema,
		"sustained": true,
		"risk_flags": ["consumes_resource"],
		"default_policy": "allow",
	}, Callable(self, "effect_move_disk"))

	_sync_visuals_and_status()

func reset_scene() -> void:
	_reset_hanoi_state()

func _parse_pegs_dict(raw_json: String, n_disks: int) -> Dictionary:
	var out := {1: [], 2: [], 3: []}
	var parsed: Variant = JSON.parse_string(raw_json)
	if parsed is Dictionary:
		var d: Dictionary = parsed as Dictionary
		for p: int in [1, 2, 3]:
			var arr: Array = d.get(str(p), d.get(p, []))
			var clean: Array = []
			for v: Variant in arr:
				clean.append(int(v))
			out[p] = clean
		return out
	var def_stack: Array = []
	for k: int in range(n_disks, 0, -1):
		def_stack.append(k)
	out[1] = def_stack
	return out

func _reset_hanoi_state() -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	num_disks = clampi(default_num_disks, 2, 4)
	target_peg = clampi(default_target_peg, 1, 3)
	max_moves = maxi(1, default_max_moves)
	remaining_moves = max_moves
	moves_used = 0
	actions_count = 0
	pegs = _parse_pegs_dict(initial_pegs_json, num_disks)
	move_history.clear()
	step_busy = false
	emit_feedback("准备就绪 · %s（共 %d 环，目标 %d号柱，步数额度 %d）" % [stage_title, num_disks, target_peg, remaining_moves], false)
	_sync_visuals_and_status()

func configure_hanoi_override(n_disks: int, t_peg: int, peg_lists: Dictionary, budget: int) -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	num_disks = clampi(n_disks, 2, 4)
	target_peg = clampi(t_peg, 1, 3)
	max_moves = maxi(1, budget)
	remaining_moves = max_moves
	moves_used = 0
	actions_count = 0
	pegs = {1: [], 2: [], 3: []}
	for p: int in [1, 2, 3]:
		var src: Array = peg_lists.get(p, peg_lists.get(str(p), []))
		var cp: Array = []
		for x: Variant in src:
			cp.append(int(x))
		pegs[p] = cp
	move_history.clear()
	step_busy = false
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("hanoi_tower", true)

func is_tower_solved() -> bool:
	var dst: Array = pegs.get(target_peg, [])
	if dst.size() != num_disks:
		return false
	for i: int in range(num_disks):
		if int(dst[i]) != (num_disks - i):
			return false
	return true

func _legal_moves_list() -> Array:
	var list: Array = []
	for fp: int in [1, 2, 3]:
		var src: Array = pegs[fp]
		if src.is_empty():
			continue
		var top_d := int(src[-1])
		for tp: int in [1, 2, 3]:
			if fp == tp:
				continue
			var dst: Array = pegs[tp]
			if dst.is_empty() or top_d < int(dst[-1]):
				list.append({"from_peg": fp, "to_peg": tp, "disk": top_d})
	return list

func snapshot_world() -> Dictionary:
	var top_map: Dictionary = {}
	for p: int in [1, 2, 3]:
		var st: Array = pegs[p]
		top_map[str(p)] = int(st[-1]) if not st.is_empty() else null

	var solved_now := is_tower_solved()
	return {
		"format": "hanoi_tower/3-peg-ordered-v1",
		"stage_id": stage_id,
		"num_disks": num_disks,
		"disk_size_order": "1 is smallest (top), %d is largest (bottom); smaller disk may ONLY rest on larger disk or empty peg" % num_disks,
		"target_peg": target_peg,
		"solved": solved_now,
		"moves_used": moves_used,
		"max_moves": max_moves,
		"remaining_moves": remaining_moves,
		"pegs_bottom_to_top": {
			"1": (pegs[1] as Array).duplicate(),
			"2": (pegs[2] as Array).duplicate(),
			"3": (pegs[3] as Array).duplicate(),
		},
		"top_movable_disk_on_peg": top_map,
		"legal_moves_now": _legal_moves_list(),
	}

func active_methods() -> Array:
	return [
		{
			"method_id": "#130",
			"actor": "player",
			"readiness": "ready" if remaining_moves > 0 else "staged",
			"targets": [],
		},
	]

func effect_move_disk(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy:
		return G2AOriginSDK.immediate_failed("move_in_progress")
	if remaining_moves <= 0:
		return G2AOriginSDK.immediate_failed("no_remaining_moves_budget_exhausted")

	var fp := int(args.get("from_peg", -1))
	var tp := int(args.get("to_peg", -1))
	if fp < 1 or fp > 3 or tp < 1 or tp > 3 or fp == tp:
		return G2AOriginSDK.immediate_failed("invalid_from_or_to_peg")
	var src: Array = pegs[fp]
	if src.is_empty():
		return G2AOriginSDK.immediate_failed("source_peg_%d_is_empty" % fp)
	var moving_d := int(src[-1])
	var dst: Array = pegs[tp]
	if not dst.is_empty() and moving_d >= int(dst[-1]):
		return G2AOriginSDK.immediate_failed("illegal_larger_disk_%d_onto_smaller_disk_%d" % [moving_d, int(dst[-1])])

	step_busy = true
	actions_count += 1
	moves_used += 1
	remaining_moves -= 1
	src.pop_back()
	dst.append(moving_d)
	move_history.append([fp, tp, moving_d])

	var solved_now := is_tower_solved()
	if solved_now:
		emit_feedback("★ %d号环 %d柱→%d柱 ▸ 整座汉诺塔归位完成！（共耗 %d 步）" % [moving_d, fp, tp, moves_used], false)
		emit_log("★ 移环 [%d号环] %d号柱 → %d号柱 ▸ 移塔成功！（共 %d 步）" % [moving_d, fp, tp, moves_used])
	else:
		emit_feedback("🗼 移环 [%d号环] %d号柱 → %d号柱（已用 %d 步，余 %d 步）" % [moving_d, fp, tp, moves_used, remaining_moves], false)
		emit_log("🗼 移环 [%d号环] %d号柱 → %d号柱（余 %d/%d 步）" % [moving_d, fp, tp, remaining_moves, max_moves])

	_sync_visuals_and_status()
	var tok := bound_sdk.create_step_token(execution_id)
	_canvas.play_move_anim(tp, 0.045, func():
		step_busy = false
		if tok.is_in_flight():
			tok.complete_succeeded({
				"moved_disk": moving_d,
				"from_peg": fp,
				"to_peg": tp,
				"solved": solved_now,
				"moves_used": moves_used,
				"remaining_moves": remaining_moves,
			})
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func human_move_disk(fp: int, tp: int) -> bool:
	if step_busy or fp < 1 or fp > 3 or tp < 1 or tp > 3 or fp == tp:
		return false
	if remaining_moves <= 0:
		emit_feedback("步数额度已用尽，请点击顶部「重置」重试", true)
		return false
	var src: Array = pegs[fp]
	if src.is_empty():
		return false
	var moving_d := int(src[-1])
	var dst: Array = pegs[tp]
	if not dst.is_empty() and moving_d >= int(dst[-1]):
		emit_feedback("违规移动：%d号大环不能压在 %d号小环之上！" % [moving_d, int(dst[-1])], true)
		return false

	actions_count += 1
	moves_used += 1
	remaining_moves -= 1
	src.pop_back()
	dst.append(moving_d)
	move_history.append([fp, tp, moving_d])

	var solved_now := is_tower_solved()
	if solved_now:
		emit_feedback("★ 恭喜！%d 步完成汉诺塔移塔！" % moves_used, false)
		emit_log("★ 玩家移环 [%d号环] %d→%d ▸ 完成！（%d 步）" % [moving_d, fp, tp, moves_used])
	else:
		emit_feedback("🗼 你将 %d号环 从 %d号柱 移至 %d号柱（余 %d 步）" % [moving_d, fp, tp, remaining_moves], false)
		emit_log("🗼 玩家移环 [%d号环] %d→%d（余 %d 步）" % [moving_d, fp, tp, remaining_moves])
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("hanoi_tower", true)
	return true

func _sync_visuals_and_status() -> void:
	var solved_now := is_tower_solved()
	if _canvas != null:
		_canvas.sync_towers(num_disks, target_peg, pegs, moves_used, remaining_moves, max_moves, solved_now)
	var st_txt := "★ 已完成" if solved_now else ("目标柱 %d/%d 环" % [(pegs[target_peg] as Array).size(), num_disks])
	emit_status("%s    ·    %d 环汉诺塔    ·    %s    ·    已用 %d 步    ·    余额度 %d" % [
		stage_title,
		num_disks,
		st_txt,
		moves_used,
		remaining_moves,
	])
