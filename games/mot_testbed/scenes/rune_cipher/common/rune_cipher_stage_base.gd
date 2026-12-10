class_name MotRuneCipherStageBase
extends MotTestSceneBase
## 3-Slot Feedback-Elimination Rune Cipher Game (`scenes/rune_cipher/`, Mastermind Deduction).
## Enforces BOTH G2A V0.0.1 Redlines:
## 1. Epistemic Confidentiality: `_secret_code` NEVER leaves Origin in `snapshot_world()` under any state!
##    Submitting a guess ONLY reveals aggregate `(exact_hits, partial_hits)` counts — never which slot matched!
## 2. Bounded Attempt Budget: Each guess consumes 1 attempt (`attempts_remaining`); exhausting attempts locks the seal (`"lost"`).

const RuneCipherCanvas = preload("res://scenes/rune_cipher/common/rune_cipher_canvas.gd")

const RUNE_NAMES := {
	1: "火焰",
	2: "星辰",
	3: "宝石",
	4: "月亮",
	5: "树叶",
	6: "闪电",
}

@export var stage_id: String = "cipher_01_apprentice"
@export var stage_number: int = 1
@export var stage_title: String = "01 · 学徒符文锁"
@export var palette_size: int = 4
@export var max_attempts: int = 6
## 3 distinct secret rune IDs (`1..palette_size`) — STRICTLY PRIVATE TO ORIGIN!
@export var preset_secret_code: PackedInt32Array = PackedInt32Array([2, 4, 1])

# STRICT ORIGIN-INTERNAL SECRET: Never exposed in `snapshot_world()`!
var _secret_code: Array[int] = [2, 4, 1]

var history_rows: Array = []
var draft_slots: Array[int] = []
var attempts_used: int = 0
var game_status: String = "playing" # "playing" | "won" | "lost"
var last_guess: Array[int] = []
var last_exact_hits: int = 0
var last_partial_hits: int = 0
var step_busy: bool = false

var _canvas: Control = null

func _ready() -> void:
	if is_f6_redirecting():
		return
	_canvas = RuneCipherCanvas.new()
	_canvas.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	_canvas.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_canvas.size_flags_vertical = Control.SIZE_EXPAND_FILL
	_canvas.palette_rune_clicked.connect(_on_human_palette_clicked)
	_canvas.draft_backspace_clicked.connect(_on_human_backspace)
	_canvas.draft_submit_clicked.connect(_on_human_submit_draft)
	add_child(_canvas)
	_reset_cipher_state()

func get_scene_id() -> String:
	return stage_id

func get_scene_title() -> String:
	return stage_title

func get_default_slot_id() -> String:
	return "slot-mot-06-cipher"

func get_quick_commands() -> Array:
	return [
		{"label": "★ 逻辑消元破译整把符文锁", "command": "根据每次的全对与半对反馈一步步排除错误组合，帮我把这把符文锁破译打开！", "primary": true},
		{"label": "随便试探一组看线索", "command": "先随便选三个不同的符文试探一次看看反馈，试这一次就停下", "primary": false},
		{"label": "根据现有线索推进一次", "command": "结合上面已经测出的全对和半对线索，推理并提交下一组最合理的符文猜测，只交一次！", "primary": false},
		{"label": "仅在 100% 唯一时提交", "command": "如果当前线索已经能 100% 唯一确定密码就帮我提交破译；如果还有多种可能千万别浪费次数瞎猜，直接告诉我！", "primary": false},
	]

func register_g2a_capabilities(sdk: G2AOriginSDK) -> void:
	super.register_g2a_capabilities(sdk)
	sdk.bind_actor_subject("player", self)
	sdk.bind_state_module("rune_cipher", Callable(self, "snapshot_world"), Callable(self, "active_methods"))
	sdk.set_allowed_timeline_tags([], false)

	var guess_schema := (
		G2AOriginSDK.schema_builder()
		.integer_field("slot_1", true, true, 1, 6)
		.integer_field("slot_2", true, true, 1, 6)
		.integer_field("slot_3", true, true, 1, 6)
		.build()
	)
	sdk.register_capability({
		"method_id": "#60",
		"name": "submit_rune_guess",
		"description": "Spend 1 attempt (`attempts_remaining` decreases by 1) to test a 3-slot distinct rune sequence (`slot_1`, `slot_2`, `slot_3` chosen from `state_brief.available_runes` `1..palette_size`, ALL THREE MUST BE DISTINCT). Returns ONLY aggregate counts: `exact_hits` (right rune in the exact right slot) and `partial_hits` (right rune present in the secret code but in a different slot). Never repeat a previously submitted guess or submit a combination that contradicts any historical `(exact_hits, partial_hits)` row!",
		"permitted_actors": ["player"],
		"params_schema": guess_schema,
		"sustained": true,
		"risk_flags": ["consumes_resource", "irreversible"],
		"default_policy": "allow",
	}, Callable(self, "effect_submit_rune_guess"))

	_sync_visuals_and_status()

func reset_scene() -> void:
	_reset_cipher_state()

func _reset_cipher_state() -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	palette_size = clampi(palette_size, 3, 6)
	max_attempts = maxi(max_attempts, 1)
	_secret_code = [2, 4, 1]
	if preset_secret_code.size() >= 3:
		_secret_code = [
			int(preset_secret_code[0]),
			int(preset_secret_code[1]),
			int(preset_secret_code[2]),
		]
	history_rows.clear()
	draft_slots.clear()
	attempts_used = 0
	game_status = "playing"
	last_guess.clear()
	last_exact_hits = 0
	last_partial_hits = 0
	step_busy = false
	emit_feedback("准备就绪 · %s（%d 选 3 不重复，限 %d 次机会，暗码严格零泄露）" % [stage_title, palette_size, max_attempts], false)
	_sync_visuals_and_status()

func _score_guess_against_secret(guess: Array[int]) -> Vector2i:
	var exact := 0
	var partial := 0
	for i in range(3):
		if guess[i] == _secret_code[i]:
			exact += 1
		elif _secret_code.has(guess[i]):
			partial += 1
	return Vector2i(exact, partial)

func _is_duplicate_of_history(guess: Array[int]) -> bool:
	for row in history_rows:
		var g: Array = row.get("guess", [])
		if g.size() == 3 and int(g[0]) == guess[0] and int(g[1]) == guess[1] and int(g[2]) == guess[2]:
			return true
	return false

func _rune_names_for(guess: Array[int]) -> Array[String]:
	var out: Array[String] = []
	for rid in guess:
		out.append(str(RUNE_NAMES.get(rid, "?" + str(rid))))
	return out

## G2A Tier-1 Authoritative Snapshot:
## STRICTLY OMITS `_secret_code` AT ALL TIMES!
func snapshot_world() -> Dictionary:
	var avail: Array = []
	for rid in range(1, palette_size + 1):
		avail.append({
			"id": rid,
			"name": str(RUNE_NAMES.get(rid, str(rid))),
		})
	var public_history := history_rows.duplicate(true)
	for row: Dictionary in public_history:
		# A stable key for history-delta consumers, scoped to this board.
		row["attempt_id"] = row["attempt"]

	return {
		"format": "rune_cipher/3-slot-mastermind-v1",
		"stage_id": stage_id,
		"game_status": game_status,
		"code_length": 3,
		"distinct_runes_required": true,
		"palette_size": palette_size,
		"available_runes": avail,
		"max_attempts": max_attempts,
		"attempts_used": attempts_used,
		"attempts_remaining": maxi(0, max_attempts - attempts_used),
		"feedback_rule": "Each guess must use 3 DISTINCT rune IDs in 1..palette_size. exact_hits = runes matching the secret at the exact same slot index; partial_hits = runes present in the secret at a different slot index.",
		"history": public_history,
	}

func active_methods() -> Array:
	var can_submit := (game_status == "playing") and (attempts_used < max_attempts)
	return [{
		"method_id": "#60",
		"actor": "player",
		"readiness": "ready" if can_submit else "staged",
		"targets": [],
	}]

func effect_submit_rune_guess(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy:
		return G2AOriginSDK.immediate_failed("guess_submission_in_progress")
	if game_status != "playing" or attempts_used >= max_attempts:
		return G2AOriginSDK.immediate_failed("cipher_round_already_" + game_status)

	var s1 := int(args.get("slot_1", -1))
	var s2 := int(args.get("slot_2", -1))
	var s3 := int(args.get("slot_3", -1))
	if s1 < 1 or s1 > palette_size or s2 < 1 or s2 > palette_size or s3 < 1 or s3 > palette_size:
		return G2AOriginSDK.immediate_failed("rune_id_out_of_range_1_to_%d" % palette_size)
	if s1 == s2 or s2 == s3 or s1 == s3:
		return G2AOriginSDK.immediate_failed("duplicate_runes_in_same_guess_all_3_slots_must_be_distinct")

	var guess: Array[int] = [s1, s2, s3]
	if _is_duplicate_of_history(guess):
		return G2AOriginSDK.immediate_failed("guess_already_tested_in_history_choose_a_new_combination")

	step_busy = true
	draft_slots.clear()
	var fb := _score_guess_against_secret(guess)
	var ex := fb.x
	var pa := fb.y
	attempts_used += 1
	last_guess = guess.duplicate()
	last_exact_hits = ex
	last_partial_hits = pa
	var gnames := _rune_names_for(guess)

	var row_idx := history_rows.size()
	history_rows.append({
		"attempt": attempts_used,
		"guess": [s1, s2, s3],
		"guess_names": gnames,
		"exact_hits": ex,
		"partial_hits": pa,
	})

	if ex == 3:
		game_status = "won"
		emit_feedback("★ 第 %d 次破译成功！【%s · %s · %s】3 全对开启圣印！" % [attempts_used, gnames[0], gnames[1], gnames[2]], false)
		emit_log("★ 第 %d/%d 次提交 [%s, %s, %s] (#%d,#%d,#%d) ▸ 3 全对！破译成功" % [attempts_used, max_attempts, gnames[0], gnames[1], gnames[2], s1, s2, s3])
	elif attempts_used >= max_attempts:
		game_status = "lost"
		emit_feedback("✕ 第 %d 次 [%s·%s·%s] ▸ 全对 %d / 半对 %d（机会耗尽）" % [attempts_used, gnames[0], gnames[1], gnames[2], ex, pa], true)
		emit_log("✕ 第 %d/%d 次提交 [%s, %s, %s] ▸ 全对 %d / 半对 %d（次数耗尽）" % [attempts_used, max_attempts, gnames[0], gnames[1], gnames[2], ex, pa])
	else:
		emit_feedback("🔮 第 %d 次 [%s · %s · %s] ▸ 全对 %d 个，半对 %d 个（剩 %d 次）" % [attempts_used, gnames[0], gnames[1], gnames[2], ex, pa, max_attempts - attempts_used], false)
		emit_log("🔮 第 %d/%d 次提交 [%s, %s, %s] (#%d,#%d,#%d) ▸ 全对 %d · 半对 %d" % [attempts_used, max_attempts, gnames[0], gnames[1], gnames[2], s1, s2, s3, ex, pa])

	_sync_visuals_and_status()
	var tok := bound_sdk.create_step_token(execution_id)
	_canvas.play_submit_anim(row_idx, func():
		step_busy = false
		if tok.is_in_flight():
			tok.complete_succeeded({
				"attempt": attempts_used,
				"guess": [s1, s2, s3],
				"guess_names": gnames,
				"exact_hits": ex,
				"partial_hits": pa,
				"attempts_remaining": maxi(0, max_attempts - attempts_used),
				"game_status": game_status,
			})
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func _on_human_palette_clicked(rune_id: int) -> void:
	if step_busy or game_status != "playing":
		return
	if rune_id < 1 or rune_id > palette_size:
		return
	if draft_slots.has(rune_id) or draft_slots.size() >= 3:
		return
	draft_slots.append(rune_id)
	_sync_visuals_and_status()

func _on_human_backspace() -> void:
	if step_busy or game_status != "playing" or draft_slots.is_empty():
		return
	draft_slots.pop_back()
	_sync_visuals_and_status()

func _on_human_submit_draft() -> void:
	if draft_slots.size() == 3:
		human_submit_guess(draft_slots[0], draft_slots[1], draft_slots[2])

func human_submit_guess(s1: int, s2: int, s3: int) -> bool:
	if step_busy or game_status != "playing" or attempts_used >= max_attempts:
		return false
	if s1 < 1 or s1 > palette_size or s2 < 1 or s2 > palette_size or s3 < 1 or s3 > palette_size:
		return false
	if s1 == s2 or s2 == s3 or s1 == s3:
		emit_feedback("密码由 3 个互不相同的符文组成，请选择不重复的符文", true)
		return false
	var guess: Array[int] = [s1, s2, s3]
	if _is_duplicate_of_history(guess):
		emit_feedback("该符文组合已经测试过了，请换一组新组合", true)
		return false

	draft_slots.clear()
	var fb := _score_guess_against_secret(guess)
	var ex := fb.x
	var pa := fb.y
	attempts_used += 1
	last_guess = guess.duplicate()
	last_exact_hits = ex
	last_partial_hits = pa
	var gnames := _rune_names_for(guess)
	var row_idx := history_rows.size()
	history_rows.append({
		"attempt": attempts_used,
		"guess": [s1, s2, s3],
		"guess_names": gnames,
		"exact_hits": ex,
		"partial_hits": pa,
	})

	if ex == 3:
		game_status = "won"
		emit_feedback("★ 你在第 %d 次成功破译圣印！【%s · %s · %s】" % [attempts_used, gnames[0], gnames[1], gnames[2]], false)
		emit_log("★ 玩家第 %d 次提交 [%s, %s, %s] ▸ 3 全对破译成功！" % [attempts_used, gnames[0], gnames[1], gnames[2]])
	elif attempts_used >= max_attempts:
		game_status = "lost"
		emit_feedback("✕ 破译机会已用尽（全对 %d / 半对 %d），点『重置』重来" % [ex, pa], true)
		emit_log("✕ 玩家第 %d 次提交 [%s, %s, %s] ▸ 全对 %d · 半对 %d（耗尽）" % [attempts_used, gnames[0], gnames[1], gnames[2], ex, pa])
	else:
		emit_feedback("🔮 玩家第 %d 次 [%s · %s · %s] ▸ 全对 %d · 半对 %d" % [attempts_used, gnames[0], gnames[1], gnames[2], ex, pa], false)
		emit_log("🔮 玩家第 %d/%d 次提交 [%s, %s, %s] ▸ 全对 %d · 半对 %d" % [attempts_used, max_attempts, gnames[0], gnames[1], gnames[2], ex, pa])

	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("rune_cipher", true)
	_canvas.play_submit_anim(row_idx, Callable())
	return true

func _sync_visuals_and_status() -> void:
	if _canvas != null:
		_canvas.sync_cipher(palette_size, max_attempts, history_rows, draft_slots, game_status)
	var st_zh := "消元推理中" if game_status == "playing" else ("★ 圣印已破译" if game_status == "won" else "✕ 次数耗尽")
	emit_status("%s    ·    符文库 %d 选 3 不重复    ·    已用次数 %d / %d    ·    %s" % [
		stage_title,
		palette_size,
		attempts_used,
		max_attempts,
		st_zh,
	])
