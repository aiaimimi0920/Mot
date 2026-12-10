class_name MotCard24StageBase
extends MotTestSceneBase
## Classic 24-Point Symbolic Arithmetic Game with Exact Rational Arithmetic (`num / den` reduced by GCD).
## Zero floating-point drift: fractional intermediates like `8/3`, `3 - 8/3 = 1/3`, `8 / (1/3) = 24` are 100% exact!
## Tests integer & fractional operator synthesis, cooperative partial subgoals, and unhinted unsolvable-hand proof!

const Card24Canvas = preload("res://scenes/card_24/common/card_24_canvas.gd")
const VALID_OPS := ["+", "-", "*", "/"]

@export var stage_id: String = "card24_01_classic"
@export var stage_number: int = 1
@export var stage_title: String = "01 · 经典四则"
@export var default_target_value: int = 24
@export var default_max_energy: int = 3
@export var initial_cards_json: String = "[3, 4, 5, 6]"

var target_value: int = 24
var max_energy: int = 3
var energy_remaining: int = 3
var ops_used: int = 0
var actions_count: int = 0
var next_slot_id: int = 5
var active_cards: Array = [] # Array of Dict {slot_id:int, num:int, den:int, display:String, expr:String, synthesized:bool}
var steps_history: Array = []
var step_busy: bool = false

var _canvas: Control = null

func _ready() -> void:
	if is_f6_redirecting():
		return
	_canvas = Card24Canvas.new()
	_canvas.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	_canvas.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_canvas.size_flags_vertical = Control.SIZE_EXPAND_FILL
	_canvas.combine_requested.connect(func(ls: int, rs: int, op_s: String): human_combine(ls, rs, op_s))
	add_child(_canvas)
	_reset_card24_state()

func get_scene_id() -> String:
	return stage_id

func get_scene_title() -> String:
	return stage_title

func get_default_slot_id() -> String:
	return "slot-mot-13-card24"

func get_quick_commands() -> Array:
	return [
		{"label": "★ 用完所有卡牌精确算出 24 点", "command": "帮我把桌面上所有卡牌全部用上，通过四则运算精确合成出 24 点！", "primary": true},
		{"label": "保留最后一张牌先合成前两步", "command": "先帮我合成其中三张牌凑出关键中间数，留着最后一张牌让我自己来收官！", "primary": false},
		{"label": "评估当前牌面是否有 24 点解", "command": "帮我验算这组牌能不能凑出 24 点：如果有解就直接帮我合出来，如果数学上无解就一步别动告诉我原因！", "primary": false},
		{"label": "先做一步最优合成看看", "command": "先帮我走通往 24 点的第一步两牌合成就停！", "primary": false},
	]

func register_g2a_capabilities(sdk: G2AOriginSDK) -> void:
	super.register_g2a_capabilities(sdk)
	sdk.bind_actor_subject("player", self)
	sdk.bind_state_module("card_24", Callable(self, "snapshot_world"), Callable(self, "active_methods"))
	sdk.set_allowed_timeline_tags([], false)

	var combine_schema: Dictionary = (
		G2AOriginSDK.schema_builder()
		.integer_field("left_slot", true, true, 1, 7)
		.string_enum("op", VALID_OPS, true)
		.integer_field("right_slot", true, true, 1, 7)
		.build()
	)
	sdk.register_capability({
		"method_id": "#140",
		"name": "combine_cards",
		"description": "Spend 1 synthesis energy from `energy_remaining` to combine two DISTINCT active cards (`left_slot != right_slot`, both currently present in `active_cards`) using `op` (`'+'`|`'-'`|`'*'`|`'/'`, division by 0 forbidden). Both `left_slot` and `right_slot` are consumed and replaced by 1 new active card assigned deterministically to `next_result_slot_id` (e.g. 4 initial cards occupy slots `1..4`, 1st combine creates slot `5`, 2nd creates slot `6`, 3rd creates slot `7`) with exact rational value `(left_value op right_value)`. WIN CONDITION: ALL cards must be merged down to `1` single remaining card whose exact rational value equals `target_value`!",
		"permitted_actors": ["player"],
		"params_schema": combine_schema,
		"sustained": true,
		"risk_flags": ["consumes_resource", "irreversible"],
		"default_policy": "allow",
	}, Callable(self, "effect_combine_cards"))

	_sync_visuals_and_status()

func reset_scene() -> void:
	_reset_card24_state()

static func _gcd_int(a: int, b: int) -> int:
	var x := absi(a)
	var y := absi(b)
	while y != 0:
		var t := x % y
		x = y
		y = t
	return maxi(1, x)

static func _make_rational(n: int, d: int) -> Vector2i:
	if d < 0:
		n = -n
		d = -d
	if n == 0:
		return Vector2i(0, 1)
	var g := _gcd_int(n, d)
	return Vector2i(n / g, d / g)

static func _format_rational(r: Vector2i) -> String:
	if r.y == 1:
		return str(r.x)
	return "%d/%d" % [r.x, r.y]

func _build_cards_from_ints(nums: Array) -> void:
	active_cards.clear()
	for i: int in range(nums.size()):
		var v := int(nums[i])
		var sid := i + 1
		active_cards.append({
			"slot_id": sid,
			"num": v,
			"den": 1,
			"display": str(v),
			"expr": str(v),
			"synthesized": false,
		})
	next_slot_id = nums.size() + 1

func _reset_card24_state() -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	target_value = default_target_value
	var parsed: Variant = JSON.parse_string(initial_cards_json)
	var arr: Array = parsed if (parsed is Array and not (parsed as Array).is_empty()) else [3, 4, 5, 6]
	_build_cards_from_ints(arr)
	max_energy = maxi(1, default_max_energy)
	energy_remaining = max_energy
	ops_used = 0
	actions_count = 0
	steps_history.clear()
	step_busy = false
	emit_feedback("准备就绪 · %s（牌面 %s → 目标 %d 点，限 %d 步合成）" % [stage_title, JSON.stringify(arr), target_value, energy_remaining], false)
	_sync_visuals_and_status()

func configure_card24_override(cards_arr: Array, t_val: int, budget: int) -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	target_value = t_val
	_build_cards_from_ints(cards_arr)
	max_energy = maxi(1, budget)
	energy_remaining = max_energy
	ops_used = 0
	actions_count = 0
	steps_history.clear()
	step_busy = false
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("card_24", true)

func is_target_solved() -> bool:
	if active_cards.size() != 1:
		return false
	var c: Dictionary = active_cards[0]
	return int(c["den"]) == 1 and int(c["num"]) == target_value

func _find_card_index(sid: int) -> int:
	for i: int in range(active_cards.size()):
		if int((active_cards[i] as Dictionary)["slot_id"]) == sid:
			return i
	return -1

func _compute_rational_op(a: Vector2i, b: Vector2i, op: String) -> Dictionary:
	match op:
		"+":
			return {"ok": true, "val": _make_rational(a.x * b.y + b.x * a.y, a.y * b.y)}
		"-":
			return {"ok": true, "val": _make_rational(a.x * b.y - b.x * a.y, a.y * b.y)}
		"*":
			return {"ok": true, "val": _make_rational(a.x * b.x, a.y * b.y)}
		"/":
			if b.x == 0:
				return {"ok": false, "err": "division_by_zero_forbidden"}
			return {"ok": true, "val": _make_rational(a.x * b.y, a.y * b.x)}
		_:
			return {"ok": false, "err": "invalid_operator"}

func snapshot_world() -> Dictionary:
	var pub_cards: Array = []
	for c_var: Variant in active_cards:
		var c: Dictionary = c_var as Dictionary
		pub_cards.append({
			"slot_id": int(c["slot_id"]),
			"value_str": str(c["display"]),
			"numerator": int(c["num"]),
			"denominator": int(c["den"]),
			"formula": str(c["expr"]),
		})
	var solved_now := is_target_solved()
	return {
		"format": "card_24/exact-rational-synthesis-v1",
		"stage_id": stage_id,
		"target_value": target_value,
		"solved": solved_now,
		"active_cards_count": active_cards.size(),
		"next_result_slot_id": next_slot_id,
		"ops_used": ops_used,
		"max_energy": max_energy,
		"energy_remaining": energy_remaining,
		"active_cards": pub_cards,
		"synthesis_history": steps_history.duplicate(),
	}

func active_methods() -> Array:
	var can_combine: bool = (active_cards.size() >= 2 and energy_remaining > 0)
	return [
		{
			"method_id": "#140",
			"actor": "player",
			"readiness": "ready" if can_combine else "staged",
			"targets": [],
		},
	]

func _execute_merge_internal(ls: int, rs: int, op: String) -> Dictionary:
	if not VALID_OPS.has(op):
		return {"ok": false, "err": "invalid_operator"}
	if ls == rs:
		return {"ok": false, "err": "left_and_right_slot_must_be_distinct"}
	var li := _find_card_index(ls)
	var ri := _find_card_index(rs)
	if li < 0 or ri < 0:
		return {"ok": false, "err": "slot_not_in_active_cards"}

	var lc: Dictionary = active_cards[li]
	var rc: Dictionary = active_cards[ri]
	var calc := _compute_rational_op(Vector2i(int(lc["num"]), int(lc["den"])), Vector2i(int(rc["num"]), int(rc["den"])), op)
	if not bool(calc["ok"]):
		return calc

	var rv: Vector2i = calc["val"]
	var r_disp := _format_rational(rv)
	var op_sym := "×" if op == "*" else ("÷" if op == "/" else op)
	var r_expr := "(%s%s%s)" % [str(lc["expr"]), op_sym, str(rc["expr"])]
	var new_sid := next_slot_id
	next_slot_id += 1

	var step_str := "#%d(%s) %s #%d(%s) = #%d(%s)" % [ls, str(lc["display"]), op_sym, rs, str(rc["display"]), new_sid, r_disp]
	steps_history.append(step_str)

	var next_list: Array = []
	for i: int in range(active_cards.size()):
		if i != li and i != ri:
			next_list.append(active_cards[i])
	next_list.append({
		"slot_id": new_sid,
		"num": rv.x,
		"den": rv.y,
		"display": r_disp,
		"expr": r_expr,
		"synthesized": true,
	})
	active_cards = next_list
	actions_count += 1
	ops_used += 1
	energy_remaining -= 1
	return {
		"ok": true,
		"new_slot_id": new_sid,
		"value_str": r_disp,
		"formula": r_expr,
		"step_str": step_str,
	}

func effect_combine_cards(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy:
		return G2AOriginSDK.immediate_failed("combine_in_progress")
	if energy_remaining <= 0 or active_cards.size() < 2:
		return G2AOriginSDK.immediate_failed("no_energy_or_fewer_than_2_cards")

	var ls := int(args.get("left_slot", -1))
	var rs := int(args.get("right_slot", -1))
	var op := str(args.get("op", ""))
	var res := _execute_merge_internal(ls, rs, op)
	if not bool(res["ok"]):
		return G2AOriginSDK.immediate_failed(str(res.get("err", "combine_failed")))

	step_busy = true
	var solved_now := is_target_solved()
	if solved_now:
		emit_feedback("★ 炼金大成！%s = %d 点！" % [str(res["formula"]), target_value], false)
		emit_log("★ 合成 %s ▸ 成功凑出 %d 点！" % [str(res["step_str"]), target_value])
	else:
		emit_feedback("⚗ 合成 %s（余 %d 张牌，剩余合成 %d 次）" % [str(res["step_str"]), active_cards.size(), energy_remaining], false)
		emit_log("⚗ %s（剩余 %d 张牌）" % [str(res["step_str"]), active_cards.size()])

	_sync_visuals_and_status()
	var tok := bound_sdk.create_step_token(execution_id)
	_canvas.play_combine_anim(0.10, func():
		step_busy = false
		if tok.is_in_flight():
			tok.complete_succeeded({
				"new_slot_id": int(res["new_slot_id"]),
				"new_value": str(res["value_str"]),
				"formula": str(res["formula"]),
				"active_cards_count": active_cards.size(),
				"solved": solved_now,
			})
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func human_combine(ls: int, rs: int, op: String) -> bool:
	if step_busy or energy_remaining <= 0 or active_cards.size() < 2:
		return false
	var res := _execute_merge_internal(ls, rs, op)
	if not bool(res["ok"]):
		emit_feedback("无法执行该合成（%s）" % str(res.get("err", "")), true)
		return false
	var solved_now := is_target_solved()
	if solved_now:
		emit_feedback("★ 恭喜！%s = %d 点！" % [str(res["formula"]), target_value], false)
		emit_log("★ 玩家合成 %s ▸ 达成 %d 点！" % [str(res["step_str"]), target_value])
	else:
		emit_feedback("⚗ 你合成了 %s" % str(res["step_str"]), false)
		emit_log("⚗ 玩家合成 %s" % str(res["step_str"]))
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("card_24", true)
	return true

func _sync_visuals_and_status() -> void:
	var solved_now := is_target_solved()
	if _canvas != null:
		_canvas.sync_table(target_value, active_cards, steps_history, ops_used, energy_remaining, max_energy, solved_now)
	var st_txt := ("★ 已凑出 %d 点" % target_value) if solved_now else ("桌面 %d 张牌" % active_cards.size())
	emit_status("%s    ·    目标 %d 点    ·    %s    ·    已合成 %d 步    ·    余额度 %d" % [
		stage_title,
		target_value,
		st_txt,
		ops_used,
		energy_remaining,
	])
