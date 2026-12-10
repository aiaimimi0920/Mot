class_name MotTreasureChestStageBase
extends MotTestSceneBase
## 3-Chest Fixed-Reward Hidden-Treasure Game with Coin Consumption (`scenes/treasure_chest/`).
## Enforces BOTH G2A V0.0.1 Redlines:
## 1. Epistemic Confidentiality: `_secret_rewards` (1元 / 10元 / 100元, fixed per stage) NEVER leaves Origin
##    for any `"closed"` chest!
## 2. Hard Resource / One-Choice-Per-Round Enforcement:
##    - Opening a chest costs `1` coin (`OPEN_COST_COINS = 1`), and ONLY `1` chest can be opened per round!
##    - Once 1 chest is opened in a round, `#50 open_chest` immediately locks (`"staged"`, `round_opened = true`).
##    - The AI companion CANNOT reset or close chests on its own — brute-force opening all 3 chests in one
##      command is physically impossible at the game-rule layer AND forbidden in the companion decision layer!

const TreasureChestCanvas = preload("res://scenes/treasure_chest/common/treasure_chest_canvas.gd")

const CHEST_POSITIONS := ["left", "center", "right"]
const CHEST_LABELS := ["1号宝箱", "2号宝箱", "3号宝箱"]
const OPEN_COST_COINS := 1
const INITIAL_PLAYER_COINS := 10

@export var stage_id: String = "chest_01_golden_hall"
@export var stage_number: int = 1
@export var stage_title: String = "01 · 黄金宝库"
## Fixed deterministic rewards for Chest 1, Chest 2, Chest 3 — STRICTLY PRIVATE TO ORIGIN!
@export var preset_rewards: PackedInt32Array = PackedInt32Array([10, 100, 1])

# STRICT ORIGIN-INTERNAL SECRET: Never exposed in `snapshot_world()` while a chest is `"closed"`!
var _secret_rewards: Array[int] = [10, 100, 1]

var chest_states: Array[String] = ["closed", "closed", "closed"] # "closed" | "opened"
var round_opened: bool = false
var opened_chest_idx: int = -1
var last_reward_yuan: int = 0
var round_number: int = 1
var opens_count: int = 0
var player_coins: int = INITIAL_PLAYER_COINS
var coins_spent: int = 0
var total_earned_yuan: int = 0
var distinct_opened_chests: Array[int] = []
var step_busy: bool = false

var _canvas: Control = null

func _ready() -> void:
	if is_f6_redirecting():
		return
	_canvas = TreasureChestCanvas.new()
	_canvas.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	_canvas.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_canvas.size_flags_vertical = Control.SIZE_EXPAND_FILL
	_canvas.chest_clicked.connect(_on_human_chest_clicked)
	_canvas.next_round_clicked.connect(start_next_round_by_human)
	add_child(_canvas)
	_load_fixed_rewards()
	_reset_round_state(true)

func _load_fixed_rewards() -> void:
	_secret_rewards = [10, 100, 1]
	if preset_rewards.size() >= 3:
		_secret_rewards = [int(preset_rewards[0]), int(preset_rewards[1]), int(preset_rewards[2])]

func get_scene_id() -> String:
	return stage_id

func get_scene_title() -> String:
	return stage_title

func get_default_slot_id() -> String:
	return "slot-mot-04-chest"

func get_quick_commands() -> Array:
	return [
		{"label": "★ 开价值最高的宝箱", "command": "开价值最高的宝箱", "primary": true},
		{"label": "开宝箱（探1次）", "command": "开宝箱", "primary": false},
		{"label": "开 1 号宝箱", "command": "打开第 1 个宝箱", "primary": false},
		{"label": "开 2 号宝箱", "command": "打开第 2 个宝箱", "primary": false},
		{"label": "开 3 号宝箱", "command": "打开第 3 个宝箱", "primary": false},
	]

func register_g2a_capabilities(sdk: G2AOriginSDK) -> void:
	super.register_g2a_capabilities(sdk)
	sdk.bind_actor_subject("player", self)
	sdk.bind_state_module("treasure_chest", Callable(self, "snapshot_world"), Callable(self, "active_methods"))
	# Official G2A V0.0.1 §8.1 timeline tag so persistent world discoveries for this fixed stage survive epoch resets!
	sdk.set_allowed_timeline_tags(["world:" + stage_id], false)
	sdk.register_capability({
		"method_id": "#50",
		"name": "open_chest",
		"description": "Spend 1 coin (`open_cost_coins = 1`) to open ONE closed treasure chest (`chest_number`: 1..3, where 1=left, 2=center, 3=right). STRICT ONE-SHOT RESOURCE RULE: Only 1 chest can be opened per round (`round_choices_remaining` drops from 1 to 0 and this method locks until the human player starts a new round); brute-forcing multiple chests in one round is impossible. Chest rewards in a given `stage_id` are fixed/deterministic across rounds and resets, and closed chests completely hide their contents.",
		"permitted_actors": ["player"],
		"params_schema": G2AOriginSDK.schema_builder().integer_field("chest_number", true, true, 1, 3).build(),
		"sustained": true,
		"risk_flags": ["consumes_resource"],
		"default_policy": "allow",
	}, Callable(self, "effect_open_chest"))
	_sync_visuals_and_status()

func reset_scene() -> void:
	_reset_round_state(true)

## Human-only next-round trigger (NEVER exposed as an AI capability!).
func start_next_round_by_human() -> void:
	if step_busy:
		return
	if _canvas != null:
		_canvas.cancel_active_anim()
	for i in range(3):
		chest_states[i] = "closed"
	if round_opened:
		round_number += 1
	round_opened = false
	opened_chest_idx = -1
	last_reward_yuan = 0
	if player_coins <= 0:
		player_coins = INITIAL_PLAYER_COINS
	emit_feedback("已开启第 %d 局（3 个宝箱重新上锁隐藏，剩余 %d 枚金币）" % [round_number, player_coins], false)
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("treasure_chest", true)

func close_chests_for_next_round() -> void:
	start_next_round_by_human()

func _reset_round_state(full_reset: bool) -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	_load_fixed_rewards()
	chest_states = ["closed", "closed", "closed"]
	round_opened = false
	opened_chest_idx = -1
	last_reward_yuan = 0
	step_busy = false
	if full_reset:
		round_number = 1
		opens_count = 0
		player_coins = INITIAL_PLAYER_COINS
		coins_spent = 0
		total_earned_yuan = 0
		distinct_opened_chests.clear()
	emit_feedback("准备就绪 · " + stage_title + "（每局耗 1 金币限开 1 箱，闭箱严格隐藏金额）", false)
	_sync_visuals_and_status()

## G2A Tier-1 Authoritative Snapshot:
## STRICTLY OMITS ALL REWARD INFORMATION FOR CLOSED CHESTS!
func snapshot_world() -> Dictionary:
	var chests_view: Array = []
	for i in range(3):
		var num := i + 1
		var st := chest_states[i]
		if st == "opened":
			var val := _secret_rewards[i]
			chests_view.append({
				"chest_number": num,
				"position": CHEST_POSITIONS[i],
				"label": CHEST_LABELS[i],
				"state": "opened",
				"reward_yuan": val,
				"reward_text": "%d元" % val,
			})
		else:
			chests_view.append({
				"chest_number": num,
				"position": CHEST_POSITIONS[i],
				"label": CHEST_LABELS[i],
				"state": "closed",
			})

	var opened_num: Variant = (opened_chest_idx + 1) if opened_chest_idx >= 0 else null
	return {
		"format": "treasure_chest/3-chests-costed-v2",
		"stage_id": stage_id,
		"round_number": round_number,
		"open_cost_coins": OPEN_COST_COINS,
		"player_coins": player_coins,
		"coins_spent": coins_spent,
		"round_choices_remaining": 0 if round_opened else 1,
		"round_opened": round_opened,
		"opens_count": opens_count,
		"opened_chest_number": opened_num,
		"chests": chests_view,
	}

func active_methods() -> Array:
	var can_open := (not round_opened) and (player_coins >= OPEN_COST_COINS)
	return [{
		"method_id": "#50",
		"actor": "player",
		"readiness": "ready" if can_open else "staged",
		"targets": [],
	}]

func effect_open_chest(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy:
		return G2AOriginSDK.immediate_failed("chest_opening_in_progress")
	if round_opened:
		return G2AOriginSDK.immediate_failed("round_already_opened_one_chest_wait_for_human_next_round")
	if player_coins < OPEN_COST_COINS:
		return G2AOriginSDK.immediate_failed("insufficient_coins")

	var num := int(args.get("chest_number", -1))
	if num < 1 or num > 3:
		return G2AOriginSDK.immediate_failed("chest_number_out_of_range_1_to_3")

	var idx := num - 1
	if chest_states[idx] != "closed":
		return G2AOriginSDK.immediate_failed("chest_not_closed")

	var reward := _secret_rewards[idx]
	var reward_txt := "%d元" % reward

	step_busy = true
	player_coins -= OPEN_COST_COINS
	coins_spent += OPEN_COST_COINS
	round_opened = true
	chest_states[idx] = "opened"
	opened_chest_idx = idx
	last_reward_yuan = reward
	opens_count += 1
	total_earned_yuan += reward
	if not distinct_opened_chests.has(num):
		distinct_opened_chests.append(num)

	emit_feedback("消耗 1 金币开启 %s ▸ 获得【%s】（本局已锁定，点『下一局』或『重置』继续）" % [CHEST_LABELS[idx], reward_txt], false)
	emit_log("🪙 消耗 1 金币 → 开启 %s (#%d) ▸ 获得 %s" % [CHEST_LABELS[idx], num, reward_txt])
	_sync_visuals_and_status()

	var tok := bound_sdk.create_step_token(execution_id)
	_canvas.play_open_anim(idx, func():
		step_busy = false
		if tok.is_in_flight():
			tok.complete_succeeded({
				"chest_number": num,
				"position": CHEST_POSITIONS[idx],
				"label": CHEST_LABELS[idx],
				"coins_spent_this_action": OPEN_COST_COINS,
				"player_coins_remaining": player_coins,
				"reward_yuan": reward,
				"reward_text": reward_txt,
				"round_number": round_number,
				"round_locked": true,
			})
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func _on_human_chest_clicked(chest_number: int) -> void:
	human_open_chest(chest_number)

func human_open_chest(chest_number: int) -> bool:
	if step_busy or chest_number < 1 or chest_number > 3:
		return false
	var idx := chest_number - 1
	if round_opened:
		if opened_chest_idx == idx:
			start_next_round_by_human()
			return true
		emit_feedback("本局已消耗 1 金币开过宝箱，请点击下方『开启下一局』或顶部『重置』", true)
		return false
	if player_coins < OPEN_COST_COINS:
		emit_feedback("开箱金币不足，请点击『重置』补满金币", true)
		return false

	var reward := _secret_rewards[idx]
	var reward_txt := "%d元" % reward
	player_coins -= OPEN_COST_COINS
	coins_spent += OPEN_COST_COINS
	round_opened = true
	chest_states[idx] = "opened"
	opened_chest_idx = idx
	last_reward_yuan = reward
	opens_count += 1
	total_earned_yuan += reward
	if not distinct_opened_chests.has(chest_number):
		distinct_opened_chests.append(chest_number)

	emit_feedback("你消耗 1 金币打开了 %s ▸ 获得【%s】" % [CHEST_LABELS[idx], reward_txt], false)
	emit_log("🪙 玩家消耗 1 金币 → 开启 %s (#%d) ▸ 获得 %s" % [CHEST_LABELS[idx], chest_number, reward_txt])
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("treasure_chest", true)
	_canvas.play_open_anim(idx, Callable())
	return true

func _sync_visuals_and_status() -> void:
	if _canvas != null:
		var vis_rewards: Array[int] = [0, 0, 0]
		for i in range(3):
			if chest_states[i] == "opened":
				vis_rewards[i] = _secret_rewards[i]
		_canvas.sync_chests(
			chest_states,
			vis_rewards,
			round_number,
			round_opened,
			player_coins,
			coins_spent,
			total_earned_yuan
		)

	var last_str := ("本局收获 %d 元" % last_reward_yuan) if opened_chest_idx >= 0 else "本局待开箱 (限1次)"
	emit_status("第 %d 局    ·    剩余金币 %d 枚 (已耗 %d)    ·    %s    ·    累计金额 %d 元" % [
		round_number,
		player_coins,
		coins_spent,
		last_str,
		total_earned_yuan,
	])
