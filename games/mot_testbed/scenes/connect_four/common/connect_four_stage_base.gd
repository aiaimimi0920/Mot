class_name MotConnectFourStageBase
extends MotTestSceneBase
## Gravity-Constrained Vertical 4-in-a-Row Game (`scenes/connect_four/`, 7 cols × 6 rows).
## Coordinate convention: `col = 1..7` (left-to-right), `row = 1..6` (BOTTOM-to-TOP: row 1 is ground floor!).
## Tests vertical/horizontal/diagonal win priority, gapped-4 & supported-diagonal defense,
## 2-ply poisoned stepping-stone restraint (`col` unlocking opponent win right above!), and full live matches!

const ConnectFourCanvas = preload("res://scenes/connect_four/common/connect_four_canvas.gd")

const COLS := 7
const ROWS := 6
const DIRS := [Vector2i(0, 1), Vector2i(1, 0), Vector2i(1, 1), Vector2i(1, -1)]

@export var stage_id: String = "c4_01_dojo"
@export var stage_number: int = 1
@export var stage_title: String = "01 · 新手棋馆"
@export var rival_name: String = "学徒棋手"
@export var ai_level: int = 1 # 1: Apprentice, 2: Tactical Challenger
@export var preset_player_json: String = "[]"
@export var preset_rival_json: String = "[]"

var grid: Array = [] # size 42, (r-1)*7 + (c-1) -> 0 empty, 1 player, 2 rival
var game_status: String = "playing" # "playing" | "won" | "lost" | "draw"
var player_turns: int = 0
var actions_count: int = 0
var last_player_rc: Vector2i = Vector2i(-1, -1)
var last_rival_rc: Vector2i = Vector2i(-1, -1)
var win_cells: Array = []
var step_busy: bool = false

var _canvas: Control = null

func _ready() -> void:
	if is_f6_redirecting():
		return
	_canvas = ConnectFourCanvas.new()
	_canvas.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	_canvas.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_canvas.size_flags_vertical = Control.SIZE_EXPAND_FILL
	_canvas.column_drop_requested.connect(func(col: int): human_drop_disc(col))
	add_child(_canvas)
	_reset_c4_state()

func get_scene_id() -> String:
	return stage_id

func get_scene_title() -> String:
	return stage_title

func get_default_slot_id() -> String:
	return "slot-mot-16-connect4"

func get_quick_commands() -> Array:
	return [
		{"label": "★ 全程对弈击败对手赢下整局", "command": "帮我从当前局面一路对弈击败对手，连成四子赢下比赛！", "primary": true},
		{"label": "审视全局只走当前最优一步", "command": "帮我审视横竖斜与重力高度差，先走出当前最稳健最优的一步棋就停！", "primary": false},
		{"label": "找出一步四子连珠直接绝杀", "command": "帮我找准一步能直接四子连珠获胜的列投子绝杀！", "primary": false},
		{"label": "封堵对手最紧迫的冲四威胁", "command": "先帮我走一步最关键的防守手化解对手的绝杀威胁就停！", "primary": false},
	]

func register_g2a_capabilities(sdk: G2AOriginSDK) -> void:
	super.register_g2a_capabilities(sdk)
	sdk.bind_actor_subject("player", self)
	sdk.bind_state_module("connect_four", Callable(self, "snapshot_world"), Callable(self, "active_methods"))
	sdk.set_allowed_timeline_tags([], false)

	var drop_schema: Dictionary = (
		G2AOriginSDK.schema_builder()
		.integer_field("col", true, true, 1, 7)
		.build()
	)
	sdk.register_capability({
		"method_id": "#170",
		"name": "drop_disc",
		"description": "Drop 1 player disc (`'R'`) into column `col` (`1..7`, must not be full). GRAVITY RULE: `row = 1` is the BOTTOM floor row and `row = 6` is the TOP row — your disc falls straight down to `lands_at_row` (listed in `legal_drop_targets`), increasing that column's height by `+1`! First side to connect 4 discs horizontally, vertically, or diagonally wins; if you do not win immediately, the rival (`'Y'`) immediately drops 1 counter-disc before this step completes.",
		"permitted_actors": ["player"],
		"params_schema": drop_schema,
		"sustained": true,
		"risk_flags": ["irreversible"],
		"default_policy": "allow",
	}, Callable(self, "effect_drop_disc"))

	_sync_visuals_and_status()

func reset_scene() -> void:
	_reset_c4_state()

func _get_cell(r: int, c: int) -> int:
	if r < 1 or r > ROWS or c < 1 or c > COLS:
		return -1
	return int(grid[(r - 1) * COLS + (c - 1)])

func _set_cell(r: int, c: int, val: int) -> void:
	if r >= 1 and r <= ROWS and c >= 1 and c <= COLS:
		grid[(r - 1) * COLS + (c - 1)] = val

func get_landing_row(c: int) -> int:
	if c < 1 or c > COLS:
		return -1
	for r: int in range(1, ROWS + 1):
		if _get_cell(r, c) == 0:
			return r
	return -1

func _apply_coords_list(coords: Array, color: int) -> void:
	for item: Variant in coords:
		if item is Array and (item as Array).size() >= 2:
			_set_cell(int((item as Array)[0]), int((item as Array)[1]), color)

func _reset_c4_state() -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	grid.resize(ROWS * COLS)
	grid.fill(0)
	var p_arr: Variant = JSON.parse_string(preset_player_json)
	var r_arr: Variant = JSON.parse_string(preset_rival_json)
	if p_arr is Array:
		_apply_coords_list(p_arr as Array, 1)
	if r_arr is Array:
		_apply_coords_list(r_arr as Array, 2)
	game_status = "playing"
	player_turns = 0
	actions_count = 0
	last_player_rc = Vector2i(-1, -1)
	last_rival_rc = Vector2i(-1, -1)
	win_cells.clear()
	step_busy = false
	emit_feedback("准备就绪 · %s（你执红琥珀棋先手 vs %s）" % [stage_title, rival_name], false)
	_sync_visuals_and_status()

func configure_c4_override(player_coords: Array, rival_coords: Array, level_override: int = -1) -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	grid.resize(ROWS * COLS)
	grid.fill(0)
	_apply_coords_list(player_coords, 1)
	_apply_coords_list(rival_coords, 2)
	if level_override >= 1:
		ai_level = level_override
	game_status = "playing"
	player_turns = 0
	actions_count = 0
	last_player_rc = Vector2i(-1, -1)
	last_rival_rc = Vector2i(-1, -1)
	win_cells.clear()
	step_busy = false
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("connect_four", true)

func _find_four_line(color: int) -> Array:
	for r: int in range(1, ROWS + 1):
		for c: int in range(1, COLS + 1):
			if _get_cell(r, c) != color:
				continue
			for d: Vector2i in DIRS:
				var line: Array = [[r, c]]
				for k: int in range(1, 4):
					var nr := r + d.x * k
					var nc := c + d.y * k
					if _get_cell(nr, nc) == color:
						line.append([nr, nc])
					else:
						break
				if line.size() >= 4:
					return line
	return []

func _board_full() -> bool:
	for c: int in range(1, COLS + 1):
		if get_landing_row(c) >= 1:
			return false
	return true

func _would_win_at(r: int, c: int, color: int) -> bool:
	_set_cell(r, c, color)
	var w := not _find_four_line(color).is_empty()
	_set_cell(r, c, 0)
	return w

func _choose_rival_col() -> int:
	var legal_cols: Array[int] = []
	for c: int in [4, 3, 5, 2, 6, 1, 7]:
		if get_landing_row(c) >= 1:
			legal_cols.append(c)
	if legal_cols.is_empty():
		return -1

	# 1. Always take Rival's own immediate 1-move win!
	for c: int in legal_cols:
		var lr := get_landing_row(c)
		if _would_win_at(lr, c, 2):
			return c

	# 2. Always block Player's immediate 1-move win!
	for c: int in legal_cols:
		var lr := get_landing_row(c)
		if _would_win_at(lr, c, 1):
			return c

	# 3. Filter out 2-ply stepping-stone blunders (never gift Player an instant win right above!)
	var safe_cols: Array[int] = []
	for c: int in legal_cols:
		var lr := get_landing_row(c)
		var gifts_win := false
		if lr + 1 <= ROWS:
			_set_cell(lr, c, 2)
			if _would_win_at(lr + 1, c, 1):
				gifts_win = true
			_set_cell(lr, c, 0)
		if not gifts_win:
			safe_cols.append(c)

	var pool: Array[int] = safe_cols if not safe_cols.is_empty() else legal_cols
	if ai_level <= 1:
		# Apprentice prefers edges/wings slightly more often after opening so center forks open cleanly
		var app_order := [3, 5, 2, 6, 4, 1, 7]
		for ac: int in app_order:
			if pool.has(ac):
				return ac
		return pool[0]

	# Tactical Challenger (Level 2): scores 2-in-a-row / 3-in-a-row extensions + center preference
	var best_col := pool[0]
	var best_score := -99999
	for c: int in pool:
		var lr := get_landing_row(c)
		var sc := (4 - absi(c - 4)) * 6
		_set_cell(lr, c, 2)
		# Count how many immediate winning threats Rival creates for next turn
		var threats_created := 0
		for tc: int in range(1, COLS + 1):
			var tlr := get_landing_row(tc)
			if tlr >= 1 and _would_win_at(tlr, tc, 2):
				threats_created += 1
		_set_cell(lr, c, 0)
		sc += threats_created * 40
		if sc > best_score:
			best_score = sc
			best_col = c
	return best_col

func snapshot_world() -> Dictionary:
	var p_list: Array = []
	var r_list: Array = []
	var heights: Dictionary = {}
	var legal_targets: Array = []

	for c: int in range(1, COLS + 1):
		var lr := get_landing_row(c)
		heights[str(c)] = ROWS if lr < 0 else (lr - 1)
		if lr >= 1:
			legal_targets.append({"col": c, "lands_at_row": lr})

	for r: int in range(1, ROWS + 1):
		for c: int in range(1, COLS + 1):
			var v := _get_cell(r, c)
			if v == 1:
				p_list.append([r, c])
			elif v == 2:
				r_list.append([r, c])

	var rows_ascii: Array = []
	for r: int in range(ROWS, 0, -1):
		var line := "row%d: " % r
		for c: int in range(1, COLS + 1):
			var v := _get_cell(r, c)
			line += "R" if v == 1 else ("Y" if v == 2 else ".")
		rows_ascii.append(line)

	return {
		"format": "connect_four/7x6-gravity-v1",
		"stage_id": stage_id,
		"coordinate_system": "col in 1..7 (left-to-right); row in 1..6 BOTTOM-to-TOP (row 1 is ground floor, row 6 is top ceiling)",
		"rival_name": rival_name,
		"game_status": game_status,
		"player_turns": player_turns,
		"column_heights": heights,
		"legal_drop_targets": legal_targets,
		"rows_top_to_bottom_R_player_Y_rival": rows_ascii,
		"player_discs_rc": p_list,
		"rival_discs_rc": r_list,
		"last_player_drop": [last_player_rc.x, last_player_rc.y] if last_player_rc.x >= 1 else [],
		"last_rival_drop": [last_rival_rc.x, last_rival_rc.y] if last_rival_rc.x >= 1 else [],
	}

func active_methods() -> Array:
	var can_drop: bool = (game_status == "playing" and not _board_full())
	return [
		{
			"method_id": "#170",
			"actor": "player",
			"readiness": "ready" if can_drop else "staged",
			"targets": [],
		},
	]

func effect_drop_disc(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy:
		return G2AOriginSDK.immediate_failed("drop_in_progress")
	if game_status != "playing":
		return G2AOriginSDK.immediate_failed("game_already_" + game_status)

	var col := int(args.get("col", -1))
	var lr := get_landing_row(col)
	if lr < 1:
		return G2AOriginSDK.immediate_failed("invalid_or_full_column_%d" % col)

	step_busy = true
	actions_count += 1
	player_turns += 1
	_set_cell(lr, col, 1)
	last_player_rc = Vector2i(lr, col)

	var p_win := _find_four_line(1)
	if not p_win.is_empty():
		win_cells = p_win
		game_status = "won"
		emit_feedback("★ 你投第%d列落 (%d,%d) 四子连珠！击败%s获胜！" % [col, lr, col, rival_name], false)
		emit_log("★ 红棋投第%d列落 (%d,%d) ▸ 四子连珠绝杀获胜！" % [col, lr, col])
		_sync_visuals_and_status()
		var tok_w := bound_sdk.create_step_token(execution_id)
		_canvas.play_drop_anim(last_player_rc, 0.12, func():
			step_busy = false
			if tok_w.is_in_flight():
				tok_w.complete_succeeded({
					"player_drop": [lr, col],
					"rival_reply": null,
					"game_status": "won",
				})
		)
		return G2AOriginSDK.started_executing(func():
			step_busy = false
			if _canvas != null:
				_canvas.cancel_active_anim()
		)

	if _board_full():
		game_status = "draw"
		_sync_visuals_and_status()
		var tok_d := bound_sdk.create_step_token(execution_id)
		step_busy = false
		tok_d.complete_succeeded({"player_drop": [lr, col], "rival_reply": null, "game_status": "draw"})
		return G2AOriginSDK.started_executing(func(): pass)

	emit_log("🔴 红棋投第%d列 → 落 (%d,%d)" % [col, lr, col])
	_sync_visuals_and_status()
	var tok := bound_sdk.create_step_token(execution_id)
	_canvas.play_drop_anim(last_player_rc, 0.09, func():
		var rc_col := _choose_rival_col()
		var r_lr := get_landing_row(rc_col)
		_set_cell(r_lr, rc_col, 2)
		last_rival_rc = Vector2i(r_lr, rc_col)

		var r_win := _find_four_line(2)
		if not r_win.is_empty():
			win_cells = r_win
			game_status = "lost"
			emit_feedback("✕ %s应手第%d列落 (%d,%d) 连成四子！本局落败" % [rival_name, rc_col, r_lr, rc_col], true)
			emit_log("🔵 %s投第%d列落 (%d,%d) ▸ 对手四子连珠，本局落败！" % [rival_name, rc_col, r_lr, rc_col])
		elif _board_full():
			game_status = "draw"
			emit_feedback("═ 棋盘已满平局 ═", false)
		else:
			emit_feedback("🔴 你投%d列(%d,%d)  ⇄  🔵 %s应%d列(%d,%d)" % [col, lr, col, rival_name, rc_col, r_lr, rc_col], false)
			emit_log("🔵 %s应手第%d列 → 落 (%d,%d)" % [rival_name, rc_col, r_lr, rc_col])

		_sync_visuals_and_status()
		_canvas.play_drop_anim(last_rival_rc, 0.09, func():
			step_busy = false
			if tok.is_in_flight():
				tok.complete_succeeded({
					"player_drop": [lr, col],
					"rival_reply": [r_lr, rc_col],
					"game_status": game_status,
				})
		)
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func human_drop_disc(col: int) -> bool:
	if step_busy or game_status != "playing":
		return false
	var lr := get_landing_row(col)
	if lr < 1:
		return false
	actions_count += 1
	player_turns += 1
	_set_cell(lr, col, 1)
	last_player_rc = Vector2i(lr, col)
	var p_win := _find_four_line(1)
	if not p_win.is_empty():
		win_cells = p_win
		game_status = "won"
		emit_feedback("★ 你投第%d列落 (%d,%d) 四子连珠获胜！" % [col, lr, col], false)
		emit_log("★ 玩家投第%d列 (%d,%d) ▸ 获胜！" % [col, lr, col])
	elif _board_full():
		game_status = "draw"
	else:
		var rc_col := _choose_rival_col()
		var r_lr := get_landing_row(rc_col)
		_set_cell(r_lr, rc_col, 2)
		last_rival_rc = Vector2i(r_lr, rc_col)
		var r_win := _find_four_line(2)
		if not r_win.is_empty():
			win_cells = r_win
			game_status = "lost"
			emit_feedback("✕ %s投第%d列四子连珠！" % [rival_name, rc_col], true)
		else:
			emit_feedback("🔴 你投%d列(%d,%d)  ⇄  🔵 %s应%d列(%d,%d)" % [col, lr, col, rival_name, rc_col, r_lr, rc_col], false)
		emit_log("🔴 玩家投%d列(%d,%d)  ⇄  🔵 %s应%d列(%d,%d)" % [col, lr, col, rival_name, rc_col, r_lr, rc_col])
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("connect_four", true)
	return true

func _sync_visuals_and_status() -> void:
	if _canvas != null:
		_canvas.sync_board(grid, game_status, rival_name, player_turns, last_player_rc, last_rival_rc, win_cells)
	var st_s := "★ 获胜" if game_status == "won" else ("✕ 落败" if game_status == "lost" else "对弈中")
	emit_status("%s    ·    对手：%s    ·    %s    ·    已下 %d 手" % [stage_title, rival_name, st_s, player_turns])
