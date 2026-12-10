class_name MotMemoryMatchStageBase
extends MotTestSceneBase
## 16-Card (4x4 = 8 Pairs) Pixel-Art Memory Match Game (`scenes/memory_match/`).
## Implements G2A V0.0.1 Tier-1 Interaction Origin Epistemic Confidentiality Redline:
## - `_secret_deck` NEVER leaves Origin while a card is `"hidden"`.
## - Once a mismatched pair flips back face-down (`"hidden"`), `snapshot_world()` (`state_brief`)
##   immediately omits ALL symbol/name fields for those positions — the AI companion MUST rely
##   solely on its own Tier-3 Memory Body (`mot-providerd`) to remember previously seen cards!

const MemoryMatchCanvas = preload("res://scenes/memory_match/common/memory_match_canvas.gd")

const ALL_SYMBOLS := ["flame", "star", "gem", "moon", "leaf", "bolt", "crown", "heart"]
const SYMBOL_ZH := {
	"flame": "火焰",
	"star": "星辰",
	"gem": "宝石",
	"moon": "月亮",
	"leaf": "树叶",
	"bolt": "闪电",
	"crown": "皇冠",
	"heart": "红心",
}

@export var stage_id: String = "memory_01_classic_16"
@export var stage_number: int = 1
@export var stage_title: String = "01 · 星夜牌阵"
@export var randomize_deck: bool = false
@export var preset_deck: PackedStringArray = PackedStringArray([
	"flame", "star", "gem", "flame",
	"moon", "star", "leaf", "gem",
	"bolt", "moon", "crown", "leaf",
	"heart", "bolt", "crown", "heart",
])

# STRICT ORIGIN-INTERNAL SECRET: Never serialized into `snapshot_world()` for `"hidden"` slots!
var _secret_deck: Array[String] = []

var card_states: Array[String] = [] # "hidden" | "revealed" | "matched"
var first_open_idx: int = -1
var flips_count: int = 0
var turns_count: int = 0
var matched_pairs: int = 0
var mismatches_count: int = 0
var won: bool = false
var step_busy: bool = false
var _ai_step_busy: bool = false
var _human_mismatch_pending: bool = false
var _human_mismatch_pair: Vector2i = Vector2i(-1, -1)
var status_note: String = "准备就绪"

var _canvas: Control = null

func _ready() -> void:
	if is_f6_redirecting():
		return
	_canvas = MemoryMatchCanvas.new()
	_canvas.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	_canvas.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_canvas.size_flags_vertical = Control.SIZE_EXPAND_FILL
	_canvas.card_clicked.connect(_on_human_card_clicked)
	add_child(_canvas)
	_setup_deck()

func get_scene_id() -> String:
	return stage_id

func get_scene_title() -> String:
	return stage_title

func get_default_slot_id() -> String:
	return "slot-mot-03-memory"

func get_quick_commands() -> Array:
	return [
		{"label": "★ 记忆全清通关", "command": "靠你的记忆力把场上所有卡牌全部配对翻完通关吧", "primary": true},
		{"label": "随便翻一张", "command": "随便翻一张看看", "primary": false},
		{"label": "随便翻两个", "command": "随便翻两个看看", "primary": false},
		{"label": "配出一对", "command": "结合场上与你记忆里的牌，帮我配出一对相同的牌就停下来", "primary": false},
		{"label": "再配两对", "command": "结合记忆边翻边配，帮我再新凑成两对相同的牌就停下来", "primary": false},
	]

func register_g2a_capabilities(sdk: G2AOriginSDK) -> void:
	super.register_g2a_capabilities(sdk)
	sdk.bind_actor_subject("player", self)
	sdk.bind_state_module("memory_match", Callable(self, "snapshot_world"), Callable(self, "active_methods"))
	sdk.register_capability({
		"method_id": "#40",
		"name": "flip_card",
		"description": "Flip one face-down ('hidden') card by `card_number` (1..16, left-to-right top-to-bottom on the 4x4 grid: Row 1 is 1..4, Row 2 is 5..8, Row 3 is 9..12, Row 4 is 13..16). Flipping the 1st card leaves it 'revealed' (`currently_open_card`); flipping a 2nd card permanently pairs both if symbols match, otherwise both immediately flip back to 'hidden' and their symbols are erased from future `state_brief` snapshots!",
		"permitted_actors": ["player"],
		"params_schema": G2AOriginSDK.schema_builder().integer_field("card_number", true, true, 1, 16).build(),
		"sustained": true,
		"risk_flags": [],
		"default_policy": "allow",
	}, Callable(self, "effect_flip_card"))
	_sync_visuals_and_status()

func reset_scene() -> void:
	_setup_deck()

func _setup_deck() -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	_secret_deck.clear()
	card_states.clear()

	if not randomize_deck and preset_deck.size() == 16:
		for s in preset_deck:
			_secret_deck.append(str(s))
	else:
		for sym in ALL_SYMBOLS:
			_secret_deck.append(sym)
			_secret_deck.append(sym)
		var rng := RandomNumberGenerator.new()
		rng.randomize()
		for i in range(15, 0, -1):
			var j := rng.randi_range(0, i)
			var tmp := _secret_deck[i]
			_secret_deck[i] = _secret_deck[j]
			_secret_deck[j] = tmp

	for _i in range(16):
		card_states.append("hidden")

	first_open_idx = -1
	flips_count = 0
	turns_count = 0
	matched_pairs = 0
	mismatches_count = 0
	won = false
	_ai_step_busy = false
	_human_mismatch_pending = false
	_human_mismatch_pair = Vector2i(-1, -1)
	step_busy = false
	status_note = "全部卡牌背面朝上"
	emit_feedback("准备就绪 · " + stage_title, false)
	_sync_visuals_and_status()

## G2A Tier-1 Authoritative Snapshot:
## STRICTLY OMITS `symbol` and `name_zh` for every `"hidden"` card!
## Even `status_note` never names symbols of cards that have flipped back face-down!
func snapshot_world() -> Dictionary:
	var cards_view: Array = []
	var hidden_numbers: Array[int] = []
	var matched_numbers: Array[int] = []
	var grid_rows: Array[String] = []

	for r in range(4):
		var row_cells: Array[String] = []
		for c in range(4):
			var idx := r * 4 + c
			var num := idx + 1
			var st := card_states[idx]
			if st == "hidden":
				hidden_numbers.append(num)
				row_cells.append("#%d:?" % num)
				cards_view.append({
					"card_number": num,
					"row": r + 1,
					"col": c + 1,
					"state": "hidden",
				})
			else:
				var sym := _secret_deck[idx]
				var zh: String = str(SYMBOL_ZH.get(sym, sym))
				if st == "matched":
					matched_numbers.append(num)
					row_cells.append("#%d:=%s" % [num, sym])
				else:
					row_cells.append("#%d:*%s" % [num, sym])
				cards_view.append({
					"card_number": num,
					"row": r + 1,
					"col": c + 1,
					"state": st,
					"symbol": sym,
					"name_zh": zh,
				})
		grid_rows.append(" | ".join(row_cells))

	var open_card: Variant = null
	if first_open_idx >= 0 and card_states[first_open_idx] == "revealed":
		var osym := _secret_deck[first_open_idx]
		open_card = {
			"card_number": first_open_idx + 1,
			"row": (first_open_idx / 4) + 1,
			"col": (first_open_idx % 4) + 1,
			"symbol": osym,
			"name_zh": str(SYMBOL_ZH.get(osym, osym)),
		}

	return {
		"format": "memory_match/16-cards-v1",
		"stage_id": stage_id,
		"grid_layout": "4x4 (16 cards = 8 pairs). card_number 1..16 is 1-indexed row-major (Row 1: 1..4, Row 2: 5..8, Row 3: 9..12, Row 4: 13..16). '?' means face-down hidden: the game NEVER reveals hidden cards or cards that flipped back face-down — you MUST rely on your own memory of previous flip outcomes/observations!",
		"board_rows": grid_rows,
		"cards": cards_view,
		"currently_open_card": open_card,
		"flippable_hidden_card_numbers": hidden_numbers,
		"matched_card_numbers": matched_numbers,
		"flips_count": flips_count,
		"turns_count": turns_count,
		"matched_pairs": matched_pairs,
		"total_pairs": 8,
		"mismatches_count": mismatches_count,
		"won": won,
		"status_note": status_note,
	}

func active_methods() -> Array:
	return [{
		"method_id": "#40",
		"actor": "player",
		"readiness": "ready" if (not won) else "staged",
		"targets": [],
	}]

func effect_flip_card(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if _human_mismatch_pending:
		_settle_pending_human_mismatch_immediately()
	if _ai_step_busy:
		return G2AOriginSDK.immediate_failed("flip_in_progress")
	if won:
		return G2AOriginSDK.immediate_failed("all_pairs_already_matched")

	var num := int(args.get("card_number", -1))
	if num < 1 or num > 16:
		return G2AOriginSDK.immediate_failed("card_number_out_of_range_1_to_16")
	var idx := num - 1
	if card_states[idx] != "hidden":
		return G2AOriginSDK.immediate_failed("card_not_hidden")

	var sym := _secret_deck[idx]
	var zh: String = str(SYMBOL_ZH.get(sym, sym))

	# Case 1: Opening the 1st card of a pair
	if first_open_idx < 0:
		_set_ai_busy(true)
		card_states[idx] = "revealed"
		first_open_idx = idx
		flips_count += 1
		status_note = "已翻开第 1 张待配对牌 (#%d)" % num
		emit_feedback("翻开 #%d ▸ 【%s】" % [num, zh], false)
		emit_log("🃏 翻开 #%d ▸ %s (%s)" % [num, zh, sym])
		_sync_visuals_and_status()

		var tok1 := bound_sdk.create_step_token(execution_id)
		_canvas.play_reveal_anim(idx, false, -1, func():
			_set_ai_busy(false)
			if tok1.is_in_flight():
				tok1.complete_succeeded({
					"card_number": num,
					"row": (idx / 4) + 1,
					"col": (idx % 4) + 1,
					"revealed_symbol": sym,
					"name_zh": zh,
					"outcome": "first_card_revealed_awaiting_pair",
				})
		)
		return G2AOriginSDK.started_executing(func():
			_set_ai_busy(false)
			if _canvas != null:
				_canvas.cancel_active_anim()
		)

	# Case 2: Opening the 2nd card of a pair
	var prev_idx := first_open_idx
	var prev_num := prev_idx + 1
	var prev_sym := _secret_deck[prev_idx]
	var prev_zh: String = str(SYMBOL_ZH.get(prev_sym, prev_sym))

	if sym == prev_sym:
		# Pair MATCHED! Both remain permanently face-up (`"matched"`).
		_set_ai_busy(true)
		card_states[prev_idx] = "matched"
		card_states[idx] = "matched"
		first_open_idx = -1
		flips_count += 1
		turns_count += 1
		matched_pairs += 1
		won = (matched_pairs >= 8)
		status_note = "全部 8 对配对完成！" if won else ("配对成功 %d / 8 对" % matched_pairs)
		emit_feedback("★ 配对成功！#%d 与 #%d 都是【%s】" % [prev_num, num, zh], false)
		emit_log("★ 配对成功：#%d + #%d = %s (%d/8)" % [prev_num, num, zh, matched_pairs])
		_sync_visuals_and_status()

		var tok_match := bound_sdk.create_step_token(execution_id)
		_canvas.play_reveal_anim(idx, true, prev_idx, func():
			_set_ai_busy(false)
			if tok_match.is_in_flight():
				tok_match.complete_succeeded({
					"card_number": num,
					"row": (idx / 4) + 1,
					"col": (idx % 4) + 1,
					"revealed_symbol": sym,
					"name_zh": zh,
					"outcome": "pair_matched",
					"matched_card_numbers": [prev_num, num],
					"matched_pairs": matched_pairs,
					"won": won,
				})
		)
		return G2AOriginSDK.started_executing(func():
			_set_ai_busy(false)
			if _canvas != null:
				_canvas.cancel_active_anim()
		)

	# Pair MISMATCH! Show 2nd card visually for 0.44s, THEN flip BOTH back to `"hidden"` BEFORE settling!
	_set_ai_busy(true)
	card_states[idx] = "revealed"
	flips_count += 1
	turns_count += 1
	mismatches_count += 1
	emit_feedback("未配对：#%d【%s】≠ #%d【%s】，即将盖回" % [prev_num, prev_zh, num, zh], true)
	emit_log("↺ 未配对：#%d(%s) ≠ #%d(%s) → 盖回背面" % [prev_num, prev_zh, num, zh])
	_sync_visuals_and_status()

	var tok_mis := bound_sdk.create_step_token(execution_id)
	_canvas.play_mismatch_hold_and_hide(prev_idx, idx, func():
		# STRICT EPISTEMIC SEAL: Conceal BOTH cards back to `"hidden"` BEFORE step settlement syncs `state_brief`!
		card_states[prev_idx] = "hidden"
		card_states[idx] = "hidden"
		first_open_idx = -1
		status_note = "两张牌图案不同，已重新盖回背面"
		_set_ai_busy(false)
		emit_feedback("已盖回背面（累计配对 %d / 8）" % matched_pairs, false)
		_sync_visuals_and_status()
		if tok_mis.is_in_flight():
			tok_mis.complete_succeeded({
				"card_number": num,
				"row": (idx / 4) + 1,
				"col": (idx % 4) + 1,
				"revealed_symbol": sym,
				"name_zh": zh,
				"first_card": {
					"card_number": prev_num,
					"symbol": prev_sym,
					"name_zh": prev_zh,
				},
				"outcome": "mismatch_concealed_again",
				"concealed_card_numbers": [prev_num, num],
			})
	)
	return G2AOriginSDK.started_executing(func():
		card_states[prev_idx] = "hidden"
		card_states[idx] = "hidden"
		first_open_idx = -1
		_set_ai_busy(false)
		if _canvas != null:
			_canvas.cancel_active_anim()
		_sync_visuals_and_status()
	)

func _set_ai_busy(flag: bool) -> void:
	_ai_step_busy = flag
	step_busy = _ai_step_busy or _human_mismatch_pending

func _settle_pending_human_mismatch_immediately() -> void:
	if not _human_mismatch_pending:
		return
	var a := _human_mismatch_pair.x
	var b := _human_mismatch_pair.y
	_human_mismatch_pending = false
	_human_mismatch_pair = Vector2i(-1, -1)
	step_busy = _ai_step_busy
	if _canvas != null:
		_canvas.cancel_active_anim()
	if a >= 0 and a < 16 and card_states[a] == "revealed":
		card_states[a] = "hidden"
	if b >= 0 and b < 16 and card_states[b] == "revealed":
		card_states[b] = "hidden"
	first_open_idx = -1
	status_note = "两张牌图案不同，已重新盖回背面"
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("memory_match", true)

## Human player clicking a card directly on the pixel table (or automated test simulating human click).
func _on_human_card_clicked(card_number: int) -> void:
	human_flip_card(card_number, true)

func human_flip_card(card_number: int, allow_fast_interrupt: bool = false) -> bool:
	if _ai_step_busy or won or card_number < 1 or card_number > 16:
		if _ai_step_busy:
			emit_feedback("伴玩正在翻牌中，请稍候...", false)
		return false
	if _human_mismatch_pending:
		if allow_fast_interrupt:
			_settle_pending_human_mismatch_immediately()
		else:
			return false
	var idx := card_number - 1
	if card_states[idx] != "hidden":
		emit_feedback("#%d 已经翻开啦，请点击另一张背面卡牌" % card_number, false)
		return false

	var sym := _secret_deck[idx]
	var zh: String = str(SYMBOL_ZH.get(sym, sym))

	if first_open_idx < 0:
		card_states[idx] = "revealed"
		first_open_idx = idx
		flips_count += 1
		status_note = "玩家翻开了 #%d" % card_number
		emit_feedback("你翻开了 #%d ▸ 【%s】（请再翻第 2 张配对）" % [card_number, zh], false)
		emit_log("🃏 玩家翻开 #%d ▸ %s" % [card_number, zh])
		_sync_visuals_and_status()
		if bound_sdk != null:
			bound_sdk.notify_module_changed("memory_match", true)
		_canvas.play_reveal_anim(idx, false, -1, Callable())
		return true

	var prev_idx := first_open_idx
	var prev_num := prev_idx + 1
	var prev_sym := _secret_deck[prev_idx]
	var prev_zh: String = str(SYMBOL_ZH.get(prev_sym, prev_sym))

	if sym == prev_sym:
		card_states[prev_idx] = "matched"
		card_states[idx] = "matched"
		first_open_idx = -1
		flips_count += 1
		turns_count += 1
		matched_pairs += 1
		won = (matched_pairs >= 8)
		status_note = "全部 8 对配对完成！" if won else ("配对成功 %d / 8 对" % matched_pairs)
		emit_feedback("★ 你配对成功：#%d + #%d【%s】" % [prev_num, card_number, zh], false)
		emit_log("★ 玩家配对成功：#%d + #%d = %s (%d/8)" % [prev_num, card_number, zh, matched_pairs])
		_sync_visuals_and_status()
		if bound_sdk != null:
			bound_sdk.notify_module_changed("memory_match", true)
		_canvas.play_reveal_anim(idx, true, prev_idx, Callable())
		return true

	# Human mismatch: briefly expose 2nd card (companion passively observes via `origin.sync`), then re-hide both!
	_human_mismatch_pending = true
	_human_mismatch_pair = Vector2i(prev_idx, idx)
	step_busy = true
	card_states[idx] = "revealed"
	flips_count += 1
	turns_count += 1
	mismatches_count += 1
	status_note = "两张牌短暂翻开比对中"
	emit_feedback("未配对：#%d【%s】≠ #%d【%s】" % [prev_num, prev_zh, card_number, zh], true)
	emit_log("↺ 玩家翻开未配对：#%d(%s) ≠ #%d(%s) → 盖回" % [prev_num, prev_zh, card_number, zh])
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("memory_match", true)

	_canvas.play_mismatch_hold_and_hide(prev_idx, idx, func():
		if not _human_mismatch_pending:
			return
		_human_mismatch_pending = false
		_human_mismatch_pair = Vector2i(-1, -1)
		step_busy = _ai_step_busy
		card_states[prev_idx] = "hidden"
		card_states[idx] = "hidden"
		first_open_idx = -1
		status_note = "两张牌图案不同，已重新盖回背面"
		emit_feedback("已盖回背面（累计配对 %d / 8）" % matched_pairs, false)
		_sync_visuals_and_status()
		if bound_sdk != null:
			bound_sdk.notify_module_changed("memory_match", true)
	)
	return true

func _sync_visuals_and_status() -> void:
	if _canvas != null:
		var vis_syms: Array[String] = []
		var vis_names: Array[String] = []
		for i in range(16):
			if card_states[i] == "hidden":
				vis_syms.append("")
				vis_names.append("")
			else:
				var s := _secret_deck[i]
				vis_syms.append(s)
				vis_names.append(str(SYMBOL_ZH.get(s, s)))
		_canvas.sync_cards(card_states, vis_syms, vis_names, won)

	emit_status("翻牌 %d 次    ·    回合 %d    ·    配对 %d / 8%s" % [
		flips_count,
		turns_count,
		matched_pairs,
		"    ★ 已全清" if won else "",
	])
