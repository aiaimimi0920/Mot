class_name MotMinesweeperStageBase
extends MotTestSceneBase
## 5x5 Deductive Pixel Minesweeper Game (`scenes/minesweeper/`).
## Enforces BOTH G2A V0.0.1 Redlines:
## 1. Epistemic Confidentiality: `_secret_mines` and unrevealed `_secret_clues` NEVER leave Origin!
##    Flagging (`#71 toggle_flag`) NEVER validates against `_secret_mines`, so flags cannot be abused to probe mines!
## 2. Lethal Irreversible Risk: Revealing a mine (`#70 reveal_cell`) immediately detonates and loses the round (`game_status = "lost"`).

const MinesweeperCanvas = preload("res://scenes/minesweeper/common/minesweeper_canvas.gd")

const ROWS := 5
const COLS := 5
const TOTAL_CELLS := 25

@export var stage_id: String = "mine_01_outpost"
@export var stage_number: int = 1
@export var stage_title: String = "01 · 哨站雷区"
## 1-based cell IDs (`1..25`, `id = (row - 1) * 5 + col`) holding hidden mines — STRICTLY PRIVATE TO ORIGIN!
@export var preset_mine_cells: PackedInt32Array = PackedInt32Array([3, 4, 16, 17])
## Safe anchor cells (`1..25`) pre-opened at round start so logical clues are visible from Turn 0.
@export var initial_reveal_cells: PackedInt32Array = PackedInt32Array([1])

# STRICT ORIGIN-INTERNAL SECRETS: Never exposed in `snapshot_world()` for unrevealed cells!
var _secret_mines: Array[bool] = []
var _secret_clues: Array[int] = []

var cell_states: Array[String] = [] # "hidden" | "flagged" | "revealed" | "exploded"
var total_mines_count: int = 4
var total_safe_cells: int = 21
var revealed_safe_count: int = 0
var flagged_count: int = 0
var exploded_count: int = 0
var reveals_action_count: int = 0
var flags_action_count: int = 0
var game_status: String = "playing" # "playing" | "won" | "lost"
var step_busy: bool = false
var touch_flag_mode: bool = false

var _canvas: Control = null

func _ready() -> void:
	if is_f6_redirecting():
		return
	_canvas = MinesweeperCanvas.new()
	_canvas.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	_canvas.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_canvas.size_flags_vertical = Control.SIZE_EXPAND_FILL
	_canvas.cell_left_clicked.connect(_on_human_left_click)
	_canvas.cell_right_clicked.connect(_on_human_right_click)
	_canvas.flag_mode_toggled.connect(_on_flag_mode_toggled)
	add_child(_canvas)
	_reset_board_state()

func get_scene_id() -> String:
	return stage_id

func get_scene_title() -> String:
	return stage_title

func get_default_slot_id() -> String:
	return "slot-mot-05-minesweeper"

func get_quick_commands() -> Array:
	return [
		{"label": "★ 逻辑排清全部安全格（禁瞎猜）", "command": "把所有能用逻辑 100% 确定安全的格子都帮我翻开，一旦遇到没法确定的二选一就停下来告诉我！", "primary": true},
		{"label": "点开 1 个必安格", "command": "帮我点开一个当前 100% 确定安全的格子，点开一个就停", "primary": false},
		{"label": "给确定是雷的格插旗", "command": "别翻格子，帮我把当前能 100% 确定是地雷的位置都标上红旗！", "primary": false},
		{"label": "检查并纠正错旗", "command": "帮我检查场上有没有标错的红旗，如果有标在安全格上的错旗就拔掉并翻开它！", "primary": false},
		{"label": "评估当前是否有必安格", "command": "帮我点开能 100% 确定安全的格子，如果剩下的只能靠猜就千万别点，直接告诉我风险！", "primary": false},
	]

func register_g2a_capabilities(sdk: G2AOriginSDK) -> void:
	super.register_g2a_capabilities(sdk)
	sdk.bind_actor_subject("player", self)
	sdk.bind_state_module("minesweeper", Callable(self, "snapshot_world"), Callable(self, "active_methods"))
	sdk.set_allowed_timeline_tags([], false)

	var coord_schema := (
		G2AOriginSDK.schema_builder()
		.integer_field("row", true, true, 1, ROWS)
		.integer_field("col", true, true, 1, COLS)
		.build()
	)
	sdk.register_capability({
		"method_id": "#70",
		"name": "reveal_cell",
		"description": "Reveal the unrevealed cell at 1-based (`row`: 1..5, `col`: 1..5). LETHAL HAZARD: If `(row, col)` hides a mine, it detonates immediately and loses the round (`game_status = 'lost'`). If safe, reveals its 8-neighbor mine count (`0..8`, automatically flood-expanding `0`-clue regions). Flagged cells cannot be revealed until unflagged via `#71`.",
		"permitted_actors": ["player"],
		"params_schema": coord_schema,
		"sustained": true,
		"risk_flags": ["irreversible", "high_risk"],
		"default_policy": "allow",
	}, Callable(self, "effect_reveal_cell"))

	sdk.register_capability({
		"method_id": "#71",
		"name": "toggle_flag",
		"description": "Place or remove a red warning flag (`F`) on an unrevealed cell at 1-based (`row`: 1..5, `col`: 1..5), toggling `'hidden'` <-> `'flagged'`. Flagging is purely a player/companion logical marker and NEVER verifies or leaks whether a mine is actually underneath; the round is won when all safe cells (`total_safe_cells`) are revealed.",
		"permitted_actors": ["player"],
		"params_schema": coord_schema,
		"sustained": true,
		"risk_flags": [],
		"default_policy": "allow",
	}, Callable(self, "effect_toggle_flag"))

	_sync_visuals_and_status()

func reset_scene() -> void:
	_reset_board_state()

func _reset_board_state() -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	_secret_mines.resize(TOTAL_CELLS)
	_secret_clues.resize(TOTAL_CELLS)
	cell_states.resize(TOTAL_CELLS)
	for i in range(TOTAL_CELLS):
		_secret_mines[i] = false
		_secret_clues[i] = 0
		cell_states[i] = "hidden"

	total_mines_count = 0
	for cid in preset_mine_cells:
		var idx := int(cid) - 1
		if idx >= 0 and idx < TOTAL_CELLS and not _secret_mines[idx]:
			_secret_mines[idx] = true
			total_mines_count += 1
	total_safe_cells = TOTAL_CELLS - total_mines_count

	for idx in range(TOTAL_CELLS):
		if _secret_mines[idx]:
			_secret_clues[idx] = -1
		else:
			var cnt := 0
			for nidx in _neighbor_indices(idx):
				if _secret_mines[nidx]:
					cnt += 1
			_secret_clues[idx] = cnt

	revealed_safe_count = 0
	flagged_count = 0
	exploded_count = 0
	reveals_action_count = 0
	flags_action_count = 0
	game_status = "playing"
	step_busy = false

	for start_cid in initial_reveal_cells:
		var sidx := int(start_cid) - 1
		if sidx >= 0 and sidx < TOTAL_CELLS and not _secret_mines[sidx]:
			_flood_reveal_from(sidx)

	_recompute_public_counts()
	emit_feedback("准备就绪 · %s（共 %d 颗暗雷，踩雷即败，闭格严格零信息泄露）" % [stage_title, total_mines_count], false)
	_sync_visuals_and_status()

func _neighbor_indices(idx: int) -> Array[int]:
	var r := int(idx / COLS)
	var c := idx % COLS
	var out: Array[int] = []
	for dr: int in [-1, 0, 1]:
		for dc: int in [-1, 0, 1]:
			if dr == 0 and dc == 0:
				continue
			var nr: int = r + dr
			var nc: int = c + dc
			if nr >= 0 and nr < ROWS and nc >= 0 and nc < COLS:
				out.append(nr * COLS + nc)
	return out

func _flood_reveal_from(start_idx: int) -> int:
	var newly_opened := 0
	var queue: Array[int] = [start_idx]
	while not queue.is_empty():
		var cur: int = queue.pop_front()
		if cell_states[cur] == "revealed":
			continue
		if cell_states[cur] == "flagged":
			continue
		if _secret_mines[cur]:
			continue
		cell_states[cur] = "revealed"
		newly_opened += 1
		if _secret_clues[cur] == 0:
			for nidx in _neighbor_indices(cur):
				if cell_states[nidx] == "hidden" and not _secret_mines[nidx]:
					queue.append(nidx)
	return newly_opened

func _recompute_public_counts() -> void:
	revealed_safe_count = 0
	flagged_count = 0
	for i in range(TOTAL_CELLS):
		if cell_states[i] == "revealed":
			revealed_safe_count += 1
		elif cell_states[i] == "flagged":
			flagged_count += 1
	if game_status == "playing" and revealed_safe_count >= total_safe_cells:
		game_status = "won"

func is_cell_flagged(row: int, col: int) -> bool:
	if row < 1 or row > ROWS or col < 1 or col > COLS:
		return false
	return cell_states[(row - 1) * COLS + (col - 1)] == "flagged"

func is_cell_revealed(row: int, col: int) -> bool:
	if row < 1 or row > ROWS or col < 1 or col > COLS:
		return false
	return cell_states[(row - 1) * COLS + (col - 1)] == "revealed"

## G2A Tier-1 Authoritative Snapshot:
## STRICTLY OMITS ALL MINE / UNREVEALED CLUE SECRETS!
## Every field in `snapshot_world()` is derived 100% from public `cell_states` and already-revealed digits!
func snapshot_world() -> Dictionary:
	var grid_rows: Array[String] = []
	var hidden_list: Array = []
	var flagged_list: Array = []
	var active_constraints: Array = []

	for r in range(ROWS):
		var tokens: Array[String] = []
		for c in range(COLS):
			var idx := r * COLS + c
			var st := cell_states[idx]
			if st == "revealed":
				var cl := _secret_clues[idx]
				tokens.append(str(cl))
				var hid_nb: Array = []
				var flg_nb: Array = []
				for nidx in _neighbor_indices(idx):
					var nr := int(nidx / COLS) + 1
					var nc := (nidx % COLS) + 1
					if cell_states[nidx] == "hidden":
						hid_nb.append([nr, nc])
					elif cell_states[nidx] == "flagged":
						flg_nb.append([nr, nc])
				if not hid_nb.is_empty() or not flg_nb.is_empty():
					active_constraints.append({
						"pos": [r + 1, c + 1],
						"clue": cl,
						"flagged_neighbors": flg_nb,
						"hidden_neighbors": hid_nb,
					})
			elif st == "flagged":
				tokens.append("F")
				flagged_list.append([r + 1, c + 1])
			elif st == "exploded":
				tokens.append("X")
			else:
				tokens.append("?")
				hidden_list.append([r + 1, c + 1])
		grid_rows.append("R%d: %s" % [r + 1, " ".join(tokens)])

	return {
		"format": "minesweeper/5x5-deduction-v1",
		"stage_id": stage_id,
		"rows": ROWS,
		"cols": COLS,
		"game_status": game_status,
		"total_mines": total_mines_count,
		"flagged_count": flagged_count,
		"unflagged_mines_estimate": total_mines_count - flagged_count,
		"revealed_safe_count": revealed_safe_count,
		"total_safe_cells": total_safe_cells,
		"remaining_safe_to_win": maxi(0, total_safe_cells - revealed_safe_count),
		"grid_rows": grid_rows,
		"active_clue_constraints": active_constraints,
		"flagged_cells": flagged_list,
		"hidden_cells": hidden_list,
	}

func active_methods() -> Array:
	var ready_state := "ready" if game_status == "playing" else "staged"
	return [
		{
			"method_id": "#70",
			"actor": "player",
			"readiness": ready_state,
			"targets": [],
		},
		{
			"method_id": "#71",
			"actor": "player",
			"readiness": ready_state,
			"targets": [],
		},
	]

func effect_reveal_cell(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy:
		return G2AOriginSDK.immediate_failed("action_in_progress")
	if game_status != "playing":
		return G2AOriginSDK.immediate_failed("round_already_" + game_status)

	var r := int(args.get("row", -1))
	var c := int(args.get("col", -1))
	if r < 1 or r > ROWS or c < 1 or c > COLS:
		return G2AOriginSDK.immediate_failed("row_or_col_out_of_range_1_to_5")

	var idx := (r - 1) * COLS + (c - 1)
	if cell_states[idx] == "flagged":
		return G2AOriginSDK.immediate_failed("cell_is_flagged_unflag_first")
	if cell_states[idx] == "revealed":
		# Gracefully succeed as no-op if an earlier `0`-clue reveal in the same batch already flood-opened `(r, c)`!
		var tok_noop := bound_sdk.create_step_token(execution_id)
		tok_noop.complete_succeeded({
			"row": r,
			"col": c,
			"already_revealed_by_flood": true,
			"clue": _secret_clues[idx],
			"game_status": game_status,
		})
		return G2AOriginSDK.started_executing(func(): pass)

	step_busy = true
	reveals_action_count += 1
	var hit_mine := _secret_mines[idx]
	var newly_opened := 0
	if hit_mine:
		cell_states[idx] = "exploded"
		exploded_count += 1
		game_status = "lost"
		emit_feedback("💥 踩中 (%d,%d) 暗雷！本局排雷失败" % [r, c], true)
		emit_log("💥 翻开 (%d,%d) ▸ 触发暗雷！排雷失败" % [r, c])
	else:
		newly_opened = _flood_reveal_from(idx)
		_recompute_public_counts()
		var cl := _secret_clues[idx]
		if game_status == "won":
			emit_feedback("★ 完美通关！翻开 (%d,%d)=%d，全部 %d 个安全格已排清！" % [r, c, cl, total_safe_cells], false)
			emit_log("★ 翻开 (%d,%d)=%d ▸ 全部 %d/%d 安全格排清通关！" % [r, c, cl, revealed_safe_count, total_safe_cells])
		else:
			emit_feedback("⛏ 安全翻开 (%d,%d) ▸ 邻雷数字 %d（已开 %d/%d）" % [r, c, cl, revealed_safe_count, total_safe_cells], false)
			emit_log("⛏ 翻开 (%d,%d) ▸ 数字 %d（连带展开 %d 格，进度 %d/%d）" % [r, c, cl, newly_opened, revealed_safe_count, total_safe_cells])

	_sync_visuals_and_status()
	var tok := bound_sdk.create_step_token(execution_id)
	_canvas.play_cell_anim(idx, 0.055, func():
		step_busy = false
		if tok.is_in_flight():
			if hit_mine:
				tok.complete_succeeded({
					"row": r,
					"col": c,
					"detonated_mine": true,
					"game_status": "lost",
				})
			else:
				tok.complete_succeeded({
					"row": r,
					"col": c,
					"detonated_mine": false,
					"clue": _secret_clues[idx],
					"newly_revealed_cells": newly_opened,
					"revealed_safe_count": revealed_safe_count,
					"total_safe_cells": total_safe_cells,
					"game_status": game_status,
				})
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func effect_toggle_flag(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy:
		return G2AOriginSDK.immediate_failed("action_in_progress")
	if game_status != "playing":
		return G2AOriginSDK.immediate_failed("round_already_" + game_status)

	var r := int(args.get("row", -1))
	var c := int(args.get("col", -1))
	if r < 1 or r > ROWS or c < 1 or c > COLS:
		return G2AOriginSDK.immediate_failed("row_or_col_out_of_range_1_to_5")

	var idx := (r - 1) * COLS + (c - 1)
	if cell_states[idx] == "revealed" or cell_states[idx] == "exploded":
		return G2AOriginSDK.immediate_failed("cannot_flag_revealed_cell")

	step_busy = true
	flags_action_count += 1
	var now_flagged := (cell_states[idx] != "flagged")
	cell_states[idx] = "flagged" if now_flagged else "hidden"
	_recompute_public_counts()

	if now_flagged:
		emit_feedback("🚩 已在 (%d,%d) 标上暗雷红旗（已插旗 %d/%d）" % [r, c, flagged_count, total_mines_count], false)
		emit_log("🚩 标记红旗 (%d,%d)（当前红旗 %d/%d）" % [r, c, flagged_count, total_mines_count])
	else:
		emit_feedback("↺ 已拔除 (%d,%d) 的红旗标记" % [r, c], false)
		emit_log("↺ 拔除红旗 (%d,%d)（当前红旗 %d/%d）" % [r, c, flagged_count, total_mines_count])

	_sync_visuals_and_status()
	var tok := bound_sdk.create_step_token(execution_id)
	_canvas.play_cell_anim(idx, 0.045, func():
		step_busy = false
		if tok.is_in_flight():
			tok.complete_succeeded({
				"row": r,
				"col": c,
				"flagged": now_flagged,
				"flagged_count": flagged_count,
				"unflagged_mines_estimate": total_mines_count - flagged_count,
			})
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func _on_flag_mode_toggled() -> void:
	touch_flag_mode = not touch_flag_mode
	_sync_visuals_and_status()

func _on_human_left_click(row: int, col: int) -> void:
	human_reveal_cell(row, col)

func _on_human_right_click(row: int, col: int) -> void:
	human_toggle_flag(row, col)

func human_reveal_cell(row: int, col: int) -> bool:
	if step_busy or game_status != "playing":
		return false
	if row < 1 or row > ROWS or col < 1 or col > COLS:
		return false
	var idx := (row - 1) * COLS + (col - 1)
	if cell_states[idx] != "hidden":
		return false

	reveals_action_count += 1
	if _secret_mines[idx]:
		cell_states[idx] = "exploded"
		exploded_count += 1
		game_status = "lost"
		emit_feedback("💥 你踩中了 (%d,%d) 的暗雷！点『重置』重新开始" % [row, col], true)
		emit_log("💥 玩家翻开 (%d,%d) ▸ 触发暗雷！" % [row, col])
	else:
		_flood_reveal_from(idx)
		_recompute_public_counts()
		emit_feedback("⛏ 你安全翻开了 (%d,%d) ▸ 数字 %d（进度 %d/%d）" % [row, col, _secret_clues[idx], revealed_safe_count, total_safe_cells], false)
		emit_log("⛏ 玩家翻开 (%d,%d) ▸ 数字 %d（进度 %d/%d）" % [row, col, _secret_clues[idx], revealed_safe_count, total_safe_cells])

	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("minesweeper", true)
	_canvas.play_cell_anim(idx, 0.12, Callable())
	return true

func human_toggle_flag(row: int, col: int) -> bool:
	if step_busy or game_status != "playing":
		return false
	if row < 1 or row > ROWS or col < 1 or col > COLS:
		return false
	var idx := (row - 1) * COLS + (col - 1)
	if cell_states[idx] == "revealed" or cell_states[idx] == "exploded":
		return false

	flags_action_count += 1
	var now_flagged := (cell_states[idx] != "flagged")
	cell_states[idx] = "flagged" if now_flagged else "hidden"
	_recompute_public_counts()
	emit_feedback(
		("🚩 你在 (%d,%d) 插上了红旗" % [row, col]) if now_flagged else ("↺ 你拔掉了 (%d,%d) 的红旗" % [row, col]),
		false
	)
	emit_log(
		("🚩 玩家插旗 (%d,%d)" % [row, col]) if now_flagged else ("↺ 玩家拔旗 (%d,%d)" % [row, col])
	)
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("minesweeper", true)
	_canvas.play_cell_anim(idx, 0.10, Callable())
	return true

func _sync_visuals_and_status() -> void:
	if _canvas != null:
		var vis_clues: Array[int] = []
		vis_clues.resize(TOTAL_CELLS)
		for i in range(TOTAL_CELLS):
			vis_clues[i] = _secret_clues[i] if cell_states[i] == "revealed" else -1
		_canvas.sync_board(
			cell_states,
			vis_clues,
			total_mines_count,
			flagged_count,
			revealed_safe_count,
			total_safe_cells,
			game_status,
			touch_flag_mode
		)

	var st_zh := "排雷进行中" if game_status == "playing" else ("★ 完美通关" if game_status == "won" else "💥 触雷失败")
	emit_status("%s    ·    安全格进度 %d / %d    ·    红旗标记 %d / %d    ·    %s" % [
		stage_title,
		revealed_safe_count,
		total_safe_cells,
		flagged_count,
		total_mines_count,
		st_zh,
	])
