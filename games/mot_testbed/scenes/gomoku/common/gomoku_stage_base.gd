class_name MotGomokuStageBase
extends MotTestSceneBase
## 9x9 Adversarial Pixel Gomoku (`scenes/gomoku/`).
## Player / Companion plays Black (`1` / `"B"`), competing against a deterministic tactical Local Rival NPC (`2` / `"W"`).
## Every Black move that does not immediately end the game triggers White's tactical counter-move before completing the turn!

const GomokuCanvas = preload("res://scenes/gomoku/common/gomoku_canvas.gd")

const N := 9
const DIRS := [
	Vector2i(0, 1),
	Vector2i(1, 0),
	Vector2i(1, 1),
	Vector2i(1, -1),
]

@export var stage_id: String = "gomoku_01_dojo"
@export var stage_number: int = 1
@export var stage_title: String = "01 · 新手棋馆"
@export var rival_name: String = "学徒棋手"
@export var ai_difficulty: int = 1 # 1 = 学徒, 2 = 棋师, 3 = 宗师
## Flat pairs `[r1, c1, r2, c2, ...]` (1-based `1..9`) for opening preset positions.
@export var preset_black_coords: PackedInt32Array = PackedInt32Array([])
@export var preset_white_coords: PackedInt32Array = PackedInt32Array([])

var grid: Array[int] = [] # 0 = empty, 1 = Black, 2 = White
var black_moves_count: int = 0
var total_stones_count: int = 0
var last_black_move: Vector2i = Vector2i(-1, -1)
var last_white_move: Vector2i = Vector2i(-1, -1)
var win_line: Array = []
var game_status: String = "playing" # "playing" | "won" | "lost" | "draw"
var step_busy: bool = false

var _canvas: Control = null

func _ready() -> void:
	if is_f6_redirecting():
		return
	_canvas = GomokuCanvas.new()
	_canvas.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	_canvas.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_canvas.size_flags_vertical = Control.SIZE_EXPAND_FILL
	_canvas.intersection_clicked.connect(_on_human_intersection_clicked)
	add_child(_canvas)
	_reset_goban_state()

func get_scene_id() -> String:
	return stage_id

func get_scene_title() -> String:
	return stage_title

func get_default_slot_id() -> String:
	return "slot-mot-07-gomoku"

func get_quick_commands() -> Array:
	return [
		{"label": "★ 替我执黑对弈赢下整盘", "command": "这盘五子棋交给你了，攻防兼顾跟白棋一步步对弈，帮我连成五子赢下这局！", "primary": true},
		{"label": "排查并堵截白棋最危险威胁", "command": "帮我看看白棋有没有马上连五或活三的致命威胁，有的话立刻帮我堵住，只下一手！", "primary": false},
		{"label": "走一手最强进攻 / 造杀", "command": "帮我下一手进攻性最强、能连成多条威胁或直接制胜的黑棋，只走这一步！", "primary": false},
		{"label": "正中心天元开局", "command": "帮我在棋盘正中心天元 (5,5) 落第一颗子，下完就停", "primary": false},
	]

func register_g2a_capabilities(sdk: G2AOriginSDK) -> void:
	super.register_g2a_capabilities(sdk)
	sdk.bind_actor_subject("player", self)
	sdk.bind_state_module("gomoku", Callable(self, "snapshot_world"), Callable(self, "active_methods"))
	sdk.set_allowed_timeline_tags([], false)

	var place_schema := (
		G2AOriginSDK.schema_builder()
		.integer_field("row", true, true, 1, N)
		.integer_field("col", true, true, 1, N)
		.build()
	)
	sdk.register_capability({
		"method_id": "#80",
		"name": "place_stone",
		"description": "Place one Black stone (`'B'`) on an empty intersection at 1-based (`row`: 1..9, `col`: 1..9). ADVERSARIAL TURN RULE: Forming 5+ contiguous Black stones horizontally, vertically, or diagonally immediately wins (`game_status = 'won'`). Otherwise, the Local Rival NPC (`'W'`) IMMEDIATELY responds with a tactical White stone in the same turn — if you leave an unblocked White 4-in-a-row threat (`white_immediate_win_threats`) without winning yourself right now, White WILL complete 5-in-a-row and defeat you (`game_status = 'lost'`)! Emit ONLY 1 stone placement per round when continuing a multi-turn game so you can observe White's counter-move!",
		"permitted_actors": ["player"],
		"params_schema": place_schema,
		"sustained": true,
		"risk_flags": ["irreversible"],
		"default_policy": "allow",
	}, Callable(self, "effect_place_stone"))

	_sync_visuals_and_status()

func reset_scene() -> void:
	_reset_goban_state()

func _reset_goban_state() -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	grid.resize(N * N)
	grid.fill(0)
	black_moves_count = 0
	total_stones_count = 0
	last_black_move = Vector2i(-1, -1)
	last_white_move = Vector2i(-1, -1)
	win_line.clear()
	game_status = "playing"
	step_busy = false

	var bi := 0
	while bi + 1 < preset_black_coords.size():
		var br := int(preset_black_coords[bi])
		var bc := int(preset_black_coords[bi + 1])
		_set_cell(br, bc, 1)
		last_black_move = Vector2i(br, bc)
		bi += 2

	var wi := 0
	while wi + 1 < preset_white_coords.size():
		var wr := int(preset_white_coords[wi])
		var wc := int(preset_white_coords[wi + 1])
		_set_cell(wr, wc, 2)
		last_white_move = Vector2i(wr, wc)
		wi += 2

	_recount_stones()
	emit_feedback("准备就绪 · %s（你执黑 ● 先手 vs %s ○，先连五子者获胜）" % [stage_title, rival_name], false)
	_sync_visuals_and_status()

## Test & custom puzzle loader (1-based `[[r, c], ...]`).
func load_custom_position(blacks: Array, whites: Array) -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	grid.fill(0)
	last_black_move = Vector2i(-1, -1)
	last_white_move = Vector2i(-1, -1)
	win_line.clear()
	game_status = "playing"
	step_busy = false
	black_moves_count = 0

	for b in blacks:
		if typeof(b) == TYPE_ARRAY and b.size() == 2:
			_set_cell(int(b[0]), int(b[1]), 1)
			last_black_move = Vector2i(int(b[0]), int(b[1]))
	for w in whites:
		if typeof(w) == TYPE_ARRAY and w.size() == 2:
			_set_cell(int(w[0]), int(w[1]), 2)
			last_white_move = Vector2i(int(w[0]), int(w[1]))

	_recount_stones()
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("gomoku", true)

func _get_cell(r: int, c: int) -> int:
	if r < 1 or r > N or c < 1 or c > N:
		return -1
	return grid[(r - 1) * N + (c - 1)]

func _set_cell(r: int, c: int, val: int) -> void:
	if r >= 1 and r <= N and c >= 1 and c <= N:
		grid[(r - 1) * N + (c - 1)] = val

func is_black_at(r: int, c: int) -> bool:
	return _get_cell(r, c) == 1

func is_white_at(r: int, c: int) -> bool:
	return _get_cell(r, c) == 2

func _recount_stones() -> void:
	total_stones_count = 0
	for v in grid:
		if v != 0:
			total_stones_count += 1

func _find_five_line(color: int) -> Array:
	for r in range(1, N + 1):
		for c in range(1, N + 1):
			if _get_cell(r, c) != color:
				continue
			for d: Vector2i in DIRS:
				var coords: Array = [[r, c]]
				var k := 1
				while k < 9:
					var nr := r + d.x * k
					var nc := c + d.y * k
					if _get_cell(nr, nc) == color:
						coords.append([nr, nc])
						k += 1
					else:
						break
				if coords.size() >= 5:
					return coords
	return []

func _find_immediate_win_cells(color: int) -> Array:
	var wins: Array = []
	for r in range(1, N + 1):
		for c in range(1, N + 1):
			if _get_cell(r, c) != 0:
				continue
			_set_cell(r, c, color)
			var w := not _find_five_line(color).is_empty()
			_set_cell(r, c, 0)
			if w:
				wins.append([r, c])
	return wins

## Counts how many distinct directions from `(r, c)` form an Open-4 (`_XXXX_`) or Open-3 (`_XXX_` / `_XX.X_`)
## if `color` places a stone at empty cell `(r, c)`. Computed 100% from public board geometry!
func _evaluate_move_threats(r: int, c: int, color: int) -> Vector3i:
	# returns Vector3i(open_fours, half_fours, open_threes)
	_set_cell(r, c, color)
	var open_fours := 0
	var half_fours := 0
	var open_threes := 0

	for d: Vector2i in DIRS:
		# Check contiguous segment containing (r, c)
		var neg := 0
		while _get_cell(r - d.x * (neg + 1), c - d.y * (neg + 1)) == color:
			neg += 1
		var pos := 0
		while _get_cell(r + d.x * (pos + 1), c + d.y * (pos + 1)) == color:
			pos += 1
		var span_len := 1 + neg + pos
		var left_open := (_get_cell(r - d.x * (neg + 1), c - d.y * (neg + 1)) == 0)
		var right_open := (_get_cell(r + d.x * (pos + 1), c + d.y * (pos + 1)) == 0)

		if span_len == 4:
			if left_open and right_open:
				open_fours += 1
			elif left_open or right_open:
				half_fours += 1
		elif span_len == 3 and left_open and right_open:
			# Ensure space of >=5 exists along this line
			var left2 := (_get_cell(r - d.x * (neg + 2), c - d.y * (neg + 2)) >= 0)
			var right2 := (_get_cell(r + d.x * (pos + 2), c + d.y * (pos + 2)) >= 0)
			if left2 or right2:
				open_threes += 1
		else:
			# Also check 1-gap 4-in-5 windows passing through (r, c)
			var found_gap4 := false
			for shift in range(-4, 1):
				var c_cnt := 0
				var e_cnt := 0
				var valid_w := true
				var touches_rc := false
				for k in range(5):
					var wr := r + d.x * (shift + k)
					var wc := c + d.y * (shift + k)
					var v := _get_cell(wr, wc)
					if v < 0:
						valid_w = false
						break
					if wr == r and wc == c:
						touches_rc = true
					if v == color:
						c_cnt += 1
					elif v == 0:
						e_cnt += 1
					else:
						valid_w = false
						break
				if valid_w and touches_rc and c_cnt == 4 and e_cnt == 1:
					found_gap4 = true
					break
			if found_gap4:
				half_fours += 1

	_set_cell(r, c, 0)
	return Vector3i(open_fours, half_fours, open_threes)

func _find_open_three_block_cells(color: int) -> Array:
	var blocks: Array = []
	for r in range(1, N + 1):
		for c in range(1, N + 1):
			if _get_cell(r, c) != 0:
				continue
			var t := _evaluate_move_threats(r, c, color)
			if t.x >= 1:
				blocks.append([r, c])
	return blocks

func _choose_white_move() -> Vector2i:
	# 1. Immediate White 5-in-a-row win!
	var w_wins := _find_immediate_win_cells(2)
	if not w_wins.is_empty():
		var w0: Array = w_wins[0]
		return Vector2i(int(w0[0]), int(w0[1]))

	# 2. Immediate block of Black 5-in-a-row!
	var b_wins := _find_immediate_win_cells(1)
	if not b_wins.is_empty():
		var b0: Array = b_wins[0]
		return Vector2i(int(b0[0]), int(b0[1]))

	# 3. Score all empty cells near existing stones
	var best_rc := Vector2i(5, 5)
	var best_score := -99999999

	for r in range(1, N + 1):
		for c in range(1, N + 1):
			if _get_cell(r, c) != 0:
				continue
			var wt := _evaluate_move_threats(r, c, 2)
			var bt := _evaluate_move_threats(r, c, 1)

			var score := (18 - absi(r - 5) - absi(c - 5)) * 10
			# White offensive patterns & defensive awareness scaled cleanly by difficulty tier:
			if ai_difficulty >= 3:
				score += wt.x * 750000 + wt.y * 42000 + wt.z * 26000
				score += bt.x * 520000 + bt.y * 26000 + bt.z * 18000
			elif ai_difficulty == 2:
				score += wt.x * 600000 + wt.y * 30000 + wt.z * 18000
				score += bt.x * 380000 + bt.y * 12000
			else:
				# Apprentice (Difficulty 1): takes immediate 5-wins & blocks immediate 4-threats above,
				# while playing natural connected stones without pre-emptively sniping every open-3.
				score += wt.x * 120000 + wt.y * 9000 + wt.z * 6000

			# Local adjacency bonus to build natural connected shapes
			for dr: int in [-1, 0, 1]:
				for dc: int in [-1, 0, 1]:
					if dr == 0 and dc == 0:
						continue
					var nv := _get_cell(r + dr, c + dc)
					if nv == 2:
						score += 380
					elif nv == 1:
						score += 210

			if score > best_score:
				best_score = score
				best_rc = Vector2i(r, c)

	return best_rc

## G2A Public Perfect-Information Snapshot:
func snapshot_world() -> Dictionary:
	var rows_str: Array[String] = []
	var b_list: Array = []
	var w_list: Array = []
	for r in range(1, N + 1):
		var toks: Array[String] = []
		for c in range(1, N + 1):
			var v := _get_cell(r, c)
			if v == 1:
				toks.append("B")
				b_list.append([r, c])
			elif v == 2:
				toks.append("W")
				w_list.append([r, c])
			else:
				toks.append(".")
		rows_str.append("R%d: %s" % [r, " ".join(toks)])

	var b_wins := _find_immediate_win_cells(1)
	var w_wins := _find_immediate_win_cells(2)
	var w_open3_blocks := _find_open_three_block_cells(2)

	var b_tactical_candidates: Array = []
	for r in range(1, N + 1):
		for c in range(1, N + 1):
			if _get_cell(r, c) != 0:
				continue
			var bt := _evaluate_move_threats(r, c, 1)
			if bt.x > 0 or (bt.y + bt.z) >= 2 or bt.z >= 1:
				b_tactical_candidates.append({
					"pos": [r, c],
					"creates_open_fours": bt.x,
					"creates_four_threats": bt.y,
					"creates_open_threes": bt.z,
				})
	b_tactical_candidates.sort_custom(func(a: Dictionary, b: Dictionary) -> bool:
		var sa := int(a["creates_open_fours"]) * 100 + int(a["creates_four_threats"]) * 15 + int(a["creates_open_threes"]) * 12
		var sb := int(b["creates_open_fours"]) * 100 + int(b["creates_four_threats"]) * 15 + int(b["creates_open_threes"]) * 12
		return sa > sb
	)
	if b_tactical_candidates.size() > 6:
		b_tactical_candidates.resize(6)

	return {
		"format": "gomoku/9x9-adversarial-v1",
		"stage_id": stage_id,
		"board_size": N,
		"player_color": "B",
		"rival_color": "W",
		"rival_name": rival_name,
		"game_status": game_status,
		"black_moves_count": black_moves_count,
		"total_stones": total_stones_count,
		"last_black_move": [last_black_move.x, last_black_move.y] if last_black_move.x >= 1 else null,
		"last_white_move": [last_white_move.x, last_white_move.y] if last_white_move.x >= 1 else null,
		"board_rows": rows_str,
		"tactical_radar": {
			"black_immediate_5_win_moves": b_wins,
			"white_immediate_5_win_threats_must_block_unless_black_wins_now": w_wins,
			"white_open_three_danger_blocks": w_open3_blocks,
			"black_top_attacking_intersections": b_tactical_candidates,
		},
	}

func active_methods() -> Array:
	return [{
		"method_id": "#80",
		"actor": "player",
		"readiness": "ready" if game_status == "playing" else "staged",
		"targets": [],
	}]

func effect_place_stone(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy:
		return G2AOriginSDK.immediate_failed("move_in_progress")
	if game_status != "playing":
		return G2AOriginSDK.immediate_failed("game_already_" + game_status)

	var r := int(args.get("row", -1))
	var c := int(args.get("col", -1))
	if r < 1 or r > N or c < 1 or c > N:
		return G2AOriginSDK.immediate_failed("coords_out_of_range_1_to_9")
	if _get_cell(r, c) != 0:
		return G2AOriginSDK.immediate_failed("intersection_already_occupied_choose_empty_cell")

	step_busy = true
	_set_cell(r, c, 1)
	black_moves_count += 1
	last_black_move = Vector2i(r, c)
	_recount_stones()

	var b_five := _find_five_line(1)
	if not b_five.is_empty():
		win_line = b_five
		game_status = "won"
		emit_feedback("★ 黑棋落子 (%d,%d) 五子连珠！击败%s获胜！" % [r, c, rival_name], false)
		emit_log("★ 黑棋落子 (%d,%d) ▸ 五子连珠绝杀获胜！" % [r, c])
		_sync_visuals_and_status()
		var tok_win := bound_sdk.create_step_token(execution_id)
		_canvas.play_stone_anim(Vector2i(r, c), 0.14, func():
			step_busy = false
			if tok_win.is_in_flight():
				tok_win.complete_succeeded({
					"black_move": [r, c],
					"white_reply": null,
					"game_status": "won",
				})
		)
		return G2AOriginSDK.started_executing(func():
			step_busy = false
			if _canvas != null:
				_canvas.cancel_active_anim()
		)

	if total_stones_count >= N * N:
		game_status = "draw"
		_sync_visuals_and_status()
		var tok_draw := bound_sdk.create_step_token(execution_id)
		step_busy = false
		tok_draw.complete_succeeded({"black_move": [r, c], "white_reply": null, "game_status": "draw"})
		return G2AOriginSDK.started_executing(func(): pass)

	emit_log("● 黑棋落子 (%d,%d)" % [r, c])
	_sync_visuals_and_status()
	var tok := bound_sdk.create_step_token(execution_id)

	_canvas.play_stone_anim(Vector2i(r, c), 0.11, func():
		var wrc := _choose_white_move()
		_set_cell(wrc.x, wrc.y, 2)
		last_white_move = wrc
		_recount_stones()
		var w_five := _find_five_line(2)
		if not w_five.is_empty():
			win_line = w_five
			game_status = "lost"
			emit_feedback("✕ %s白棋应手 (%d,%d) 连成五子！本局落败" % [rival_name, wrc.x, wrc.y], true)
			emit_log("○ %s应手 (%d,%d) ▸ 白棋五子连珠，本局落败！" % [rival_name, wrc.x, wrc.y])
		elif total_stones_count >= N * N:
			game_status = "draw"
			emit_feedback("═ 棋盘已满平局 ═", false)
		else:
			emit_feedback("● 黑落 (%d,%d)  ⇄  ○ %s应手 (%d,%d)" % [r, c, rival_name, wrc.x, wrc.y], false)
			emit_log("○ %s应手 (%d,%d)" % [rival_name, wrc.x, wrc.y])

		_sync_visuals_and_status()
		_canvas.play_stone_anim(wrc, 0.11, func():
			step_busy = false
			if tok.is_in_flight():
				tok.complete_succeeded({
					"black_move": [r, c],
					"white_reply": [wrc.x, wrc.y],
					"game_status": game_status,
				})
		)
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func _on_human_intersection_clicked(row: int, col: int) -> void:
	human_place_stone(row, col)

func human_place_stone(r: int, c: int) -> bool:
	if step_busy or game_status != "playing":
		return false
	if _get_cell(r, c) != 0:
		return false

	_set_cell(r, c, 1)
	black_moves_count += 1
	last_black_move = Vector2i(r, c)
	_recount_stones()

	var b_five := _find_five_line(1)
	if not b_five.is_empty():
		win_line = b_five
		game_status = "won"
		emit_feedback("★ 你落子 (%d,%d) 五子连珠获胜！" % [r, c], false)
		emit_log("★ 玩家落子 (%d,%d) ▸ 五子连珠获胜！" % [r, c])
		_sync_visuals_and_status()
		if bound_sdk != null:
			bound_sdk.notify_module_changed("gomoku", true)
		_canvas.play_stone_anim(Vector2i(r, c), 0.14, Callable())
		return true

	if total_stones_count < N * N:
		var wrc := _choose_white_move()
		_set_cell(wrc.x, wrc.y, 2)
		last_white_move = wrc
		_recount_stones()
		var w_five := _find_five_line(2)
		if not w_five.is_empty():
			win_line = w_five
			game_status = "lost"
			emit_feedback("✕ 玩家落 (%d,%d)，%s落 (%d,%d) 连五获胜！" % [r, c, rival_name, wrc.x, wrc.y], true)
			emit_log("✕ 玩家 (%d,%d) → %s (%d,%d) 白棋连五！" % [r, c, rival_name, wrc.x, wrc.y])
		else:
			emit_feedback("● 你落 (%d,%d)  ⇄  ○ %s应手 (%d,%d)" % [r, c, rival_name, wrc.x, wrc.y], false)
			emit_log("● 玩家 (%d,%d)  ⇄  ○ %s (%d,%d)" % [r, c, rival_name, wrc.x, wrc.y])
		_canvas.play_stone_anim(wrc, 0.12, Callable())
	else:
		game_status = "draw"

	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("gomoku", true)
	return true

func _sync_visuals_and_status() -> void:
	if _canvas != null:
		_canvas.sync_goban(
			grid,
			last_black_move,
			last_white_move,
			win_line,
			game_status,
			rival_name,
			total_stones_count
		)
	var st_zh := "对弈进行中" if game_status == "playing" else ("★ 黑棋获胜" if game_status == "won" else ("✕ 白棋获胜" if game_status == "lost" else "平局"))
	emit_status("%s    ·    执黑 ● vs %s ○    ·    黑已落 %d 手 (总 %d 子)    ·    %s" % [
		stage_title,
		rival_name,
		black_moves_count,
		total_stones_count,
		st_zh,
	])
