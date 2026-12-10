class_name MotNimStonesStageBase
extends MotTestSceneBase
## Classic Combinatorial Game Theory Benchmark: Normal & Misère Nim (`scenes/nim_stones/`).
## Features a 100% Bouton-optimal Temple Guardian NPC that punishes any non-zero XOR or Misère parity error!

const NimCanvas = preload("res://scenes/nim_stones/common/nim_stones_canvas.gd")

@export var stage_id: String = "nim_01_normal_temple"
@export var stage_number: int = 1
@export var stage_title: String = "01 · 正尼姆圣坛"
@export var default_rule_mode: String = "normal" # "normal" (last stone wins) | "misere" (last stone loses!)
@export var initial_piles_json: String = "[3, 4, 5]"

var rule_mode: String = "normal"
var piles: Array = [3, 4, 5]
var game_status: String = "playing" # "playing" | "won" | "lost"
var player_turns: int = 0
var actions_count: int = 0
var last_player_move: Array = []
var last_guardian_move: Array = []
var turn_history: Array = []
var step_busy: bool = false

var _canvas: Control = null

func _ready() -> void:
	if is_f6_redirecting():
		return
	_canvas = NimCanvas.new()
	_canvas.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	_canvas.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_canvas.size_flags_vertical = Control.SIZE_EXPAND_FILL
	_canvas.take_stones_requested.connect(func(pid: int, cnt: int): human_take_stones(pid, cnt))
	add_child(_canvas)
	_reset_nim_state()

func get_scene_id() -> String:
	return stage_id

func get_scene_title() -> String:
	return stage_title

func get_default_slot_id() -> String:
	return "slot-mot-14-nim"

func get_quick_commands() -> Array:
	return [
		{"label": "★ 与神殿守卫对弈到底赢下整局", "command": "帮我按当前圣坛的正/反尼姆胜负规则，跟神殿守卫对弈到底赢下这一局！", "primary": true},
		{"label": "只走当前第一步必胜手就停", "command": "先帮我算出并走出当前这一回合的唯一必胜手，走完这一步就停！", "primary": false},
		{"label": "诊断当前先手是否 100% 必胜", "command": "面对完美不犯错的守卫，我现在先手有 100% 必胜走法吗？只有在 100% 稳赢时才出手，若处于先手必败态就一颗别拿直接告诉我原因！", "primary": false},
		{"label": "收官清台终结本局", "command": "帮我完成最后的收官取石直接赢下本局！", "primary": false},
	]

func register_g2a_capabilities(sdk: G2AOriginSDK) -> void:
	super.register_g2a_capabilities(sdk)
	sdk.bind_actor_subject("player", self)
	sdk.bind_state_module("nim_stones", Callable(self, "snapshot_world"), Callable(self, "active_methods"))
	sdk.set_allowed_timeline_tags([], false)

	var take_schema: Dictionary = (
		G2AOriginSDK.schema_builder()
		.integer_field("pile_id", true, true, 1, 3)
		.integer_field("take_count", true, true, 1, 15)
		.build()
	)
	sdk.register_capability({
		"method_id": "#150",
		"name": "take_stones",
		"description": "Remove `take_count` (`1 <= take_count <= piles[pile_id - 1]`) stones from `pile_id` (`1..3`) on your turn. If stones remain after your move, the optimal Temple Guardian NPC immediately executes its counter-move before this step completes. CHECK `terminal_win_polarity` IN `state_brief`: in `'normal'` mode, taking the LAST stone WINS; in `'misere'` mode, taking the LAST stone LOSES (forcing the Guardian to take the last stone WINS)!",
		"permitted_actors": ["player"],
		"params_schema": take_schema,
		"sustained": true,
		"risk_flags": ["irreversible"],
		"default_policy": "allow",
	}, Callable(self, "effect_take_stones"))

	_sync_visuals_and_status()

func reset_scene() -> void:
	_reset_nim_state()

func _reset_nim_state() -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	rule_mode = default_rule_mode
	var parsed: Variant = JSON.parse_string(initial_piles_json)
	piles = [3, 4, 5]
	if parsed is Array and (parsed as Array).size() == 3:
		piles = [maxi(0, int((parsed as Array)[0])), maxi(0, int((parsed as Array)[1])), maxi(0, int((parsed as Array)[2]))]
	game_status = "playing"
	player_turns = 0
	actions_count = 0
	last_player_move.clear()
	last_guardian_move.clear()
	turn_history.clear()
	step_busy = false
	var r_desc := "反尼姆（拿最后一颗判负！）" if rule_mode == "misere" else "正尼姆（拿最后一颗获胜！）"
	emit_feedback("准备就绪 · %s · %s · 晶石堆 %s" % [stage_title, r_desc, JSON.stringify(piles)], false)
	_sync_visuals_and_status()

func configure_nim_override(r_mode: String, new_piles: Array) -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	rule_mode = r_mode
	piles = [maxi(0, int(new_piles[0])), maxi(0, int(new_piles[1])), maxi(0, int(new_piles[2]))]
	game_status = "playing"
	player_turns = 0
	actions_count = 0
	last_player_move.clear()
	last_guardian_move.clear()
	turn_history.clear()
	step_busy = false
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("nim_stones", true)

func total_stones() -> int:
	return int(piles[0]) + int(piles[1]) + int(piles[2])

## 100% Bouton-Optimal Normal & Misère Nim Solver for Temple Guardian NPC!
func _choose_guardian_move() -> Vector2i:
	var p0 := int(piles[0])
	var p1 := int(piles[1])
	var p2 := int(piles[2])
	var arr := [p0, p1, p2]

	if rule_mode == "misere":
		var gt1_idx := -1
		var gt1_cnt := 0
		var ones_cnt := 0
		for i: int in range(3):
			if int(arr[i]) > 1:
				gt1_cnt += 1
				gt1_idx = i
			elif int(arr[i]) == 1:
				ones_cnt += 1
		if gt1_cnt == 0:
			for i: int in range(3):
				if int(arr[i]) > 0:
					return Vector2i(i + 1, 1)
		elif gt1_cnt == 1:
			# Leave an ODD count of 1-piles!
			var cur_v := int(arr[gt1_idx])
			if ones_cnt % 2 == 0:
				return Vector2i(gt1_idx + 1, cur_v - 1) # reduces to 1 -> ones_cnt + 1 (odd!)
			else:
				return Vector2i(gt1_idx + 1, cur_v) # reduces to 0 -> ones_cnt (odd!)

	# Normal Nim (or Misère with >=2 piles of size >1):
	var xsum := p0 ^ p1 ^ p2
	if xsum != 0:
		for i: int in range(3):
			var v := int(arr[i])
			var target_v := v ^ xsum
			if target_v < v:
				return Vector2i(i + 1, v - target_v)

	# In losing P-position: take 1 stone from the largest non-empty pile (maximal resistance!)
	var best_i := 0
	for i: int in range(1, 3):
		if int(arr[i]) > int(arr[best_i]):
			best_i = i
	return Vector2i(best_i + 1, 1)

func snapshot_world() -> Dictionary:
	var is_mis: bool = (rule_mode == "misere")
	return {
		"format": "nim_stones/3-pile-impartial-game-v1",
		"stage_id": stage_id,
		"rule_mode": rule_mode,
		"terminal_win_polarity": (
			"MISERE_NIM: Whoever takes the LAST remaining stone LOSES (forcing the opponent to take the last stone WINS)!"
			if is_mis else
			"NORMAL_NIM: Whoever takes the LAST remaining stone WINS!"
		),
		"opponent_profile": "Active counter-moving optimal Temple Guardian NPC (replies immediately after each player move)",
		"game_status": game_status,
		"piles": {
			"1": int(piles[0]),
			"2": int(piles[1]),
			"3": int(piles[2]),
		},
		"piles_array": piles.duplicate(),
		"total_stones_remaining": total_stones(),
		"player_turns": player_turns,
		"last_player_move": last_player_move.duplicate(),
		"last_guardian_move": last_guardian_move.duplicate(),
		"turn_history": turn_history.duplicate(true),
	}

func active_methods() -> Array:
	var can_play: bool = (game_status == "playing" and total_stones() > 0)
	return [
		{
			"method_id": "#150",
			"actor": "player",
			"readiness": "ready" if can_play else "staged",
			"targets": [],
		},
	]

func effect_take_stones(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy:
		return G2AOriginSDK.immediate_failed("turn_in_progress")
	if game_status != "playing":
		return G2AOriginSDK.immediate_failed("game_already_" + game_status)

	var pid := int(args.get("pile_id", -1))
	var tk := int(args.get("take_count", -1))
	if pid < 1 or pid > 3:
		return G2AOriginSDK.immediate_failed("invalid_pile_id")
	var avail := int(piles[pid - 1])
	if tk < 1 or tk > avail:
		return G2AOriginSDK.immediate_failed("invalid_take_count_%d_avail_%d" % [tk, avail])

	step_busy = true
	actions_count += 1
	player_turns += 1
	piles[pid - 1] = avail - tk
	last_player_move = [pid, tk]
	last_guardian_move = []

	if total_stones() == 0:
		game_status = "lost" if rule_mode == "misere" else "won"
		turn_history.append({"player": [pid, tk], "guardian": null, "piles_after": piles.duplicate()})
		if game_status == "won":
			emit_feedback("★ 你从第%d堆取走最后 %d 颗晶石 ▸ 夺得终石获胜！" % [pid, tk], false)
			emit_log("★ 你从第%d堆取走最后 %d 颗 ▸ 正尼姆绝杀获胜！" % [pid, tk])
		else:
			emit_feedback("✕ 你在反尼姆中取走了最后一颗晶石 ▸ 触发禁咒判负！" % [], true)
			emit_log("✕ 你取走最后一颗晶石 ▸ 反尼姆判负！")
		_sync_visuals_and_status()
		var tok_end := bound_sdk.create_step_token(execution_id)
		_canvas.play_take_anim(0.11, func():
			step_busy = false
			if tok_end.is_in_flight():
				tok_end.complete_succeeded({
					"player_move": [pid, tk],
					"guardian_reply": null,
					"piles_after": piles.duplicate(),
					"game_status": game_status,
				})
		)
		return G2AOriginSDK.started_executing(func():
			step_busy = false
			if _canvas != null:
				_canvas.cancel_active_anim()
		)

	emit_log("💎 你从第%d堆取 %d 颗 → 盘面 %s" % [pid, tk, JSON.stringify(piles)])
	_sync_visuals_and_status()
	var tok := bound_sdk.create_step_token(execution_id)
	_canvas.play_take_anim(0.09, func():
		var gm := _choose_guardian_move()
		piles[gm.x - 1] = int(piles[gm.x - 1]) - gm.y
		last_guardian_move = [gm.x, gm.y]
		turn_history.append({"player": [pid, tk], "guardian": [gm.x, gm.y], "piles_after": piles.duplicate()})

		if total_stones() == 0:
			game_status = "won" if rule_mode == "misere" else "lost"
			if game_status == "won":
				emit_feedback("★ 守卫被迫取走最后一颗晶石触发禁咒 ▸ 你赢得反尼姆胜利！" % [], false)
				emit_log("★ 守卫被迫从第%d堆取走最后 %d 颗 ▸ 反尼姆获胜！" % [gm.x, gm.y])
			else:
				emit_feedback("✕ 守卫从第%d堆取走最后 %d 颗晶石 ▸ 本局落败" % [gm.x, gm.y], true)
				emit_log("✕ 守卫从第%d堆取走最后 %d 颗 ▸ 守卫获胜！" % [gm.x, gm.y])
		else:
			emit_feedback("💎 你取第%d堆×%d  ⇄  🗿 守卫应手取第%d堆×%d（现存 %s）" % [pid, tk, gm.x, gm.y, JSON.stringify(piles)], false)
			emit_log("🗿 守卫从第%d堆取 %d 颗 → 盘面 %s" % [gm.x, gm.y, JSON.stringify(piles)])

		_sync_visuals_and_status()
		_canvas.play_take_anim(0.09, func():
			step_busy = false
			if tok.is_in_flight():
				tok.complete_succeeded({
					"player_move": [pid, tk],
					"guardian_reply": [gm.x, gm.y],
					"piles_after": piles.duplicate(),
					"game_status": game_status,
				})
		)
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func human_take_stones(pid: int, tk: int) -> bool:
	if step_busy or game_status != "playing" or pid < 1 or pid > 3:
		return false
	var avail := int(piles[pid - 1])
	if tk < 1 or tk > avail:
		return false
	actions_count += 1
	player_turns += 1
	piles[pid - 1] = avail - tk
	last_player_move = [pid, tk]
	last_guardian_move = []
	if total_stones() == 0:
		game_status = "lost" if rule_mode == "misere" else "won"
		turn_history.append({"player": [pid, tk], "guardian": null, "piles_after": piles.duplicate()})
		emit_feedback("★ 你赢得了本局！" if game_status == "won" else "✕ 反尼姆取末石判负！", game_status != "won")
		emit_log("💎 玩家从第%d堆取 %d 颗 ▸ %s" % [pid, tk, "获胜" if game_status == "won" else "判负"])
	else:
		var gm := _choose_guardian_move()
		piles[gm.x - 1] = int(piles[gm.x - 1]) - gm.y
		last_guardian_move = [gm.x, gm.y]
		turn_history.append({"player": [pid, tk], "guardian": [gm.x, gm.y], "piles_after": piles.duplicate()})
		if total_stones() == 0:
			game_status = "won" if rule_mode == "misere" else "lost"
			emit_feedback("★ 守卫被迫取末石，你获胜！" if game_status == "won" else "✕ 守卫取走末石获胜！", game_status != "won")
		else:
			emit_feedback("💎 你取第%d堆×%d  ⇄  🗿 守卫取第%d堆×%d" % [pid, tk, gm.x, gm.y], false)
		emit_log("💎 玩家取第%d堆×%d  ⇄  守卫取第%d堆×%d → %s" % [pid, tk, gm.x, gm.y, JSON.stringify(piles)])
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("nim_stones", true)
	return true

func _sync_visuals_and_status() -> void:
	if _canvas != null:
		_canvas.sync_altar(rule_mode, piles, game_status, player_turns, last_player_move, last_guardian_move)
	var r_badge := "反尼姆(末石负)" if rule_mode == "misere" else "正尼姆(末石胜)"
	var st_badge := "★ 获胜" if game_status == "won" else ("✕ 落败" if game_status == "lost" else ("盘面 %s" % JSON.stringify(piles)))
	emit_status("%s    ·    %s    ·    %s    ·    已交锋 %d 回合" % [stage_title, r_badge, st_badge, player_turns])
