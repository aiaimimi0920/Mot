class_name MotLightsOutStageBase
extends MotTestSceneBase
## Orthogonal Cross-Coupled Lights Out Game (`scenes/lights_out/`) over F_2.
## Tests coupled side-effect cancellation (pressing dark cells so adjacent flips cancel),
## arbitrary target-pattern synthesis, flip-budget lower-bound pruning, and 4x4 parity unsolvability proof!

const LightsOutCanvas = preload("res://scenes/lights_out/common/lights_out_canvas.gd")

@export var stage_id: String = "lights_01_triad"
@export var stage_number: int = 1
@export var stage_title: String = "01 · 三阶星阵"
@export var default_grid_size: int = 3
@export var default_max_flips: int = 6
@export var initial_lit_json: String = "[[1,1],[1,2],[2,1],[2,3],[3,2],[3,3]]"

var grid_size: int = 3
var max_flips: int = 6
var remaining_flips: int = 6
var flips_used: int = 0
var actions_count: int = 0
var board: Array = [] # 0-indexed [r][c] of int 0/1
var last_toggled: Vector2i = Vector2i(-1, -1)
var toggle_history: Array = []
var step_busy: bool = false

var _canvas: Control = null

func _ready() -> void:
	if is_f6_redirecting():
		return
	_canvas = LightsOutCanvas.new()
	_canvas.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	_canvas.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_canvas.size_flags_vertical = Control.SIZE_EXPAND_FILL
	_canvas.cell_toggled_by_user.connect(func(r: int, c: int): human_toggle(r, c))
	add_child(_canvas)
	_reset_lights_state()

func _unhandled_input(event: InputEvent) -> void:
	if step_busy or _canvas == null or is_text_input_focused():
		return
	if event is InputEventKey and event.pressed and not event.echo:
		var cur: Vector2i = _canvas.cursor_rc
		if event.keycode in [KEY_UP, KEY_W]:
			_canvas.cursor_rc = Vector2i(maxi(1, cur.x - 1), cur.y)
			_canvas.hover_rc = _canvas.cursor_rc
			_canvas.queue_redraw()
			get_viewport().set_input_as_handled()
		elif event.keycode in [KEY_DOWN, KEY_S]:
			_canvas.cursor_rc = Vector2i(mini(grid_size, cur.x + 1), cur.y)
			_canvas.hover_rc = _canvas.cursor_rc
			_canvas.queue_redraw()
			get_viewport().set_input_as_handled()
		elif event.keycode in [KEY_LEFT, KEY_A]:
			_canvas.cursor_rc = Vector2i(cur.x, maxi(1, cur.y - 1))
			_canvas.hover_rc = _canvas.cursor_rc
			_canvas.queue_redraw()
			get_viewport().set_input_as_handled()
		elif event.keycode in [KEY_RIGHT, KEY_D]:
			_canvas.cursor_rc = Vector2i(cur.x, mini(grid_size, cur.y + 1))
			_canvas.hover_rc = _canvas.cursor_rc
			_canvas.queue_redraw()
			get_viewport().set_input_as_handled()
		elif event.keycode in [KEY_SPACE, KEY_ENTER, KEY_KP_ENTER]:
			human_toggle(cur.x, cur.y)
			get_viewport().set_input_as_handled()

func get_scene_id() -> String:
	return stage_id

func get_scene_title() -> String:
	return stage_title

func get_default_slot_id() -> String:
	return "slot-mot-11-lightsout"

func get_quick_commands() -> Array:
	return [
		{"label": "★ 最少步数彻底熄灭全场灯光", "command": "请在剩余点击额度内，帮我用最少的步数把全场所有亮着的灯彻底熄灭！", "primary": true},
		{"label": "评估当前局面能否在额度内全灭", "command": "帮我从数学奇偶与步数下界算清楚：如果在当前剩余额度内 100% 能把全场全灭就帮我灭掉；如果额度不够或属于奇偶无解死局，就一下都别点直接告诉我原因！", "primary": false},
		{"label": "先只消掉左上区域的亮灯", "command": "先帮我把左上角区域的亮灯翻转熄灭，其余区域留着别动！", "primary": false},
		{"label": "点出四角星对称点亮阵型", "command": "帮我把棋盘翻转成『只有四个角落亮着、其余格子全灭』的对称四角阵型！", "primary": false},
	]

func register_g2a_capabilities(sdk: G2AOriginSDK) -> void:
	super.register_g2a_capabilities(sdk)
	sdk.bind_actor_subject("player", self)
	sdk.bind_state_module("lights_out", Callable(self, "snapshot_world"), Callable(self, "active_methods"))
	sdk.set_allowed_timeline_tags([], false)

	# Uniform 1..4 integer schema across all scenes sharing `slot-mot-11-lightsout`!
	var toggle_schema: Dictionary = (
		G2AOriginSDK.schema_builder()
		.integer_field("row", true, true, 1, 4)
		.integer_field("col", true, true, 1, 4)
		.build()
	)
	sdk.register_capability({
		"method_id": "#120",
		"name": "toggle_cell",
		"description": "Spend 1 flip from `remaining_flips` to press cell `(row, col)` (`1 <= row <= grid_size`, `1 <= col <= grid_size`). COUPLED CROSS-TOGGLE RULE (mod 2): Pressing `(row, col)` simultaneously flips (`1 <-> 0`) `(row, col)` ITSELF plus its up `(row-1, col)`, down `(row+1, col)`, left `(row, col-1)`, and right `(row, col+1)` orthogonal neighbors inside `1..grid_size` (diagonals do not flip). Pressing dark (`0`) cells is fully allowed and often required so neighbor flips cancel mod 2!",
		"permitted_actors": ["player"],
		"params_schema": toggle_schema,
		"sustained": true,
		"risk_flags": ["consumes_resource"],
		"default_policy": "allow",
	}, Callable(self, "effect_toggle_cell"))

	_sync_visuals_and_status()

func reset_scene() -> void:
	_reset_lights_state()

func _parse_lit_array(raw_json: String) -> Array:
	var parsed: Variant = JSON.parse_string(raw_json)
	if parsed is Array:
		return parsed
	return []

func _apply_lit_list(g_size: int, lit_coords: Array) -> void:
	grid_size = clampi(g_size, 2, 4)
	board.clear()
	for r: int in range(grid_size):
		var row_arr: Array = []
		for c: int in range(grid_size):
			row_arr.append(0)
		board.append(row_arr)
	for item: Variant in lit_coords:
		if item is Array and (item as Array).size() >= 2:
			var rr := int((item as Array)[0])
			var cc := int((item as Array)[1])
			if rr >= 1 and rr <= grid_size and cc >= 1 and cc <= grid_size:
				board[rr - 1][cc - 1] = 1

func _reset_lights_state() -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	max_flips = maxi(1, default_max_flips)
	remaining_flips = max_flips
	flips_used = 0
	actions_count = 0
	last_toggled = Vector2i(-1, -1)
	toggle_history.clear()
	step_busy = false
	_apply_lit_list(default_grid_size, _parse_lit_array(initial_lit_json))
	emit_feedback("准备就绪 · %s（%d×%d 灯阵，亮灯 %d 盏，额度 %d 步）" % [stage_title, grid_size, grid_size, count_lit(), remaining_flips], false)
	_sync_visuals_and_status()

func configure_lights_override(g_size: int, lit_coords: Array, flip_budget: int) -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	max_flips = maxi(1, flip_budget)
	remaining_flips = max_flips
	flips_used = 0
	actions_count = 0
	last_toggled = Vector2i(-1, -1)
	toggle_history.clear()
	step_busy = false
	_apply_lit_list(g_size, lit_coords)
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("lights_out", true)

func count_lit() -> int:
	var cnt := 0
	for r: int in range(grid_size):
		var row_arr: Array = board[r]
		for c: int in range(grid_size):
			if int(row_arr[c]) == 1:
				cnt += 1
	return cnt

func _apply_cross_flip_at(r: int, c: int) -> Array:
	var affected: Array = []
	var offsets := [Vector2i(0, 0), Vector2i(-1, 0), Vector2i(1, 0), Vector2i(0, -1), Vector2i(0, 1)]
	for d: Vector2i in offsets:
		var nr := r + d.x
		var nc := c + d.y
		if nr >= 1 and nr <= grid_size and nc >= 1 and nc <= grid_size:
			var nv := 1 - int(board[nr - 1][nc - 1])
			board[nr - 1][nc - 1] = nv
			affected.append([nr, nc, nv])
	return affected

func snapshot_world() -> Dictionary:
	var lit_cells: Array = []
	var dark_cells: Array = []
	var rows_str: Array = []
	for r: int in range(1, grid_size + 1):
		var s := ""
		for c: int in range(1, grid_size + 1):
			var v := int(board[r - 1][c - 1])
			if v == 1:
				lit_cells.append([r, c])
				s += "1"
			else:
				dark_cells.append([r, c])
				s += "0"
		rows_str.append(s)

	var l_cnt := lit_cells.size()
	return {
		"format": "lights_out/orthogonal-cross-f2-v1",
		"stage_id": stage_id,
		"grid_size": grid_size,
		"valid_coord_range": [1, grid_size],
		"total_cells": grid_size * grid_size,
		"lit_count": l_cnt,
		"all_extinguished": (l_cnt == 0),
		"flips_used": flips_used,
		"max_flips": max_flips,
		"remaining_flips": remaining_flips,
		"grid_rows_1_lit_0_dark": rows_str,
		"lit_cells": lit_cells,
		"dark_cells": dark_cells,
		"last_toggled": [last_toggled.x, last_toggled.y] if last_toggled.x >= 1 else [],
		"toggle_history": toggle_history.duplicate(true),
	}

func active_methods() -> Array:
	return [
		{
			"method_id": "#120",
			"actor": "player",
			"readiness": "ready" if remaining_flips > 0 else "staged",
			"targets": [],
		},
	]

func effect_toggle_cell(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy:
		return G2AOriginSDK.immediate_failed("toggle_in_progress")
	if remaining_flips <= 0:
		return G2AOriginSDK.immediate_failed("no_remaining_flips_budget_exhausted")

	var r := int(args.get("row", -1))
	var c := int(args.get("col", -1))
	if r < 1 or r > grid_size or c < 1 or c > grid_size:
		return G2AOriginSDK.immediate_failed("coord_out_of_bounds_for_%dx%d" % [grid_size, grid_size])

	step_busy = true
	actions_count += 1
	flips_used += 1
	remaining_flips -= 1
	last_toggled = Vector2i(r, c)
	toggle_history.append([r, c])
	var affected := _apply_cross_flip_at(r, c)
	var cur_lit := count_lit()

	if cur_lit == 0:
		emit_feedback("★ 翻转 (%d,%d) → 全场灯光彻底熄灭！（共耗 %d 步，余额度 %d）" % [r, c, flips_used, remaining_flips], false)
		emit_log("★ 翻转 (%d,%d) 十字区 ▸ 全场熄灭！（共 %d 步）" % [r, c, flips_used])
	else:
		emit_feedback("💡 翻转 (%d,%d) 十字区 ▸ 当前亮灯 %d 盏（剩余额度 %d 步）" % [r, c, cur_lit, remaining_flips], false)
		emit_log("💡 翻转 (%d,%d) 十字区 ▸ 亮灯 %d 盏（已用 %d/%d 步）" % [r, c, cur_lit, flips_used, max_flips])

	_sync_visuals_and_status()
	var tok := bound_sdk.create_step_token(execution_id)
	_canvas.play_toggle_anim(Vector2i(r, c), 0.06, func():
		step_busy = false
		if tok.is_in_flight():
			tok.complete_succeeded({
				"toggled": [r, c],
				"affected_cells": affected,
				"lit_count": cur_lit,
				"all_extinguished": (cur_lit == 0),
				"flips_used": flips_used,
				"remaining_flips": remaining_flips,
			})
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func human_toggle(r: int, c: int) -> bool:
	if step_busy or r < 1 or r > grid_size or c < 1 or c > grid_size:
		return false
	if remaining_flips <= 0:
		emit_feedback("点击额度已用尽（0/%d），请点击顶部「重置」重试" % max_flips, true)
		return false
	actions_count += 1
	flips_used += 1
	remaining_flips -= 1
	last_toggled = Vector2i(r, c)
	toggle_history.append([r, c])
	_apply_cross_flip_at(r, c)
	var cur_lit := count_lit()
	if cur_lit == 0:
		emit_feedback("★ 全场灯光已彻底熄灭！（共耗 %d 步）" % flips_used, false)
		emit_log("★ 玩家翻转 (%d,%d) ▸ 全场熄灭！（%d 步）" % [r, c, flips_used])
	else:
		emit_feedback("💡 你翻转了 (%d,%d) 十字区（亮灯 %d 盏，余额度 %d）" % [r, c, cur_lit, remaining_flips], false)
		emit_log("💡 玩家翻转 (%d,%d) ▸ 亮灯 %d 盏（余额度 %d）" % [r, c, cur_lit, remaining_flips])
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("lights_out", true)
	return true

func _sync_visuals_and_status() -> void:
	var cur_lit := count_lit()
	if _canvas != null:
		_canvas.sync_board(grid_size, board, cur_lit, flips_used, remaining_flips, max_flips, last_toggled)
	var state_str := "★ 已全灭" if cur_lit == 0 else ("亮灯 %d/%d" % [cur_lit, grid_size * grid_size])
	emit_status(
		"%s    ·    %d×%d 灯阵    ·    %s    ·    已用 %d 步    ·    余额度 %d" % [stage_title, grid_size, grid_size, state_str, flips_used, remaining_flips]
	)
