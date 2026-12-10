class_name MotWaterJugsStageBase
extends MotTestSceneBase
## Classic State-Space Conservation & Bézout GCD Benchmark: Water Jugs (`scenes/water_jugs/`).
## Tests multi-step remainder transfer (`5L & 3L -> 4L`, `9L & 4L -> 6L`), container-specific targets,
## budget lower-bound pruning, and zero-hint GCD divisibility impossibility proofs (`gcd(a,b) ∤ T`)!

const WaterJugsCanvas = preload("res://scenes/water_jugs/common/water_jugs_canvas.gd")

@export var stage_id: String = "jugs_01_classic_5_3"
@export var stage_number: int = 1
@export var stage_title: String = "01 · 五三量四"
@export var default_cap_a: int = 5
@export var default_cap_b: int = 3
@export var default_target_liters: int = 4
@export var default_target_mode: String = "either" # "either" | "jug_1" | "jug_2" | "total_sum"
@export var default_max_ops: int = 8

var cap_a: int = 5
var cap_b: int = 3
var vol_a: int = 0
var vol_b: int = 0
var target_liters: int = 4
var target_mode: String = "either"
var max_ops: int = 8
var remaining_ops: int = 8
var ops_used: int = 0
var actions_count: int = 0
var history_steps: Array = []
var step_busy: bool = false

var _canvas: Control = null

func _ready() -> void:
	if is_f6_redirecting():
		return
	_canvas = WaterJugsCanvas.new()
	_canvas.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	_canvas.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_canvas.size_flags_vertical = Control.SIZE_EXPAND_FILL
	_canvas.fill_clicked.connect(func(jid: int): human_fill(jid))
	_canvas.empty_clicked.connect(func(jid: int): human_empty(jid))
	_canvas.pour_clicked.connect(func(fj: int, tj: int): human_pour(fj, tj))
	add_child(_canvas)
	_reset_jugs_state()

func get_scene_id() -> String:
	return stage_id

func get_scene_title() -> String:
	return stage_title

func get_default_slot_id() -> String:
	return "slot-mot-15-jugs"

func get_quick_commands() -> Array:
	return [
		{"label": "★ 最少步数精确量出目标水量", "command": "请在剩余步数额度内，帮我用最少步数精确量出目标水量！", "primary": true},
		{"label": "将目标水量恰好装入 2号小瓶", "command": "帮我把 2 升水恰好装进 2号小瓶里就停！", "primary": false},
		{"label": "评估这两个容量能否量出目标", "command": "帮我从数论公约数算算这两个水壶能不能量出目标水量：能就直接量出来，不能就一步别动告诉我原因！", "primary": false},
		{"label": "让两瓶水加起来等于 7 升", "command": "帮我让两个水瓶里的水合计正好等于 7 升！", "primary": false},
	]

func register_g2a_capabilities(sdk: G2AOriginSDK) -> void:
	super.register_g2a_capabilities(sdk)
	sdk.bind_actor_subject("player", self)
	sdk.bind_state_module("water_jugs", Callable(self, "snapshot_world"), Callable(self, "active_methods"))
	sdk.set_allowed_timeline_tags([], false)

	var single_jug_schema: Dictionary = (
		G2AOriginSDK.schema_builder()
		.integer_field("jug_id", true, true, 1, 2)
		.build()
	)
	sdk.register_capability({
		"method_id": "#160",
		"name": "fill_jug",
		"description": "Spend 1 step from `remaining_ops` to fill `jug_id` (`1` or `2`) completely to its full capacity from the water tap (`jug_1 -> cap_1`, `jug_2 -> cap_2`). Requires the jug is not already full.",
		"permitted_actors": ["player"],
		"params_schema": single_jug_schema,
		"sustained": true,
		"risk_flags": ["consumes_resource"],
		"default_policy": "allow",
	}, Callable(self, "effect_fill_jug"))

	sdk.register_capability({
		"method_id": "#161",
		"name": "empty_jug",
		"description": "Spend 1 step from `remaining_ops` to empty `jug_id` (`1` or `2`) completely into the drain (`0` liters). Requires the jug is not already empty.",
		"permitted_actors": ["player"],
		"params_schema": single_jug_schema,
		"sustained": true,
		"risk_flags": ["consumes_resource"],
		"default_policy": "allow",
	}, Callable(self, "effect_empty_jug"))

	var pour_schema: Dictionary = (
		G2AOriginSDK.schema_builder()
		.integer_field("from_jug", true, true, 1, 2)
		.integer_field("to_jug", true, true, 1, 2)
		.build()
	)
	sdk.register_capability({
		"method_id": "#162",
		"name": "pour_jug",
		"description": "Spend 1 step from `remaining_ops` to pour water from `from_jug` (`1..2`) into `to_jug` (`1..2`, `from_jug != to_jug`) until EITHER `from_jug` becomes empty (`0`) OR `to_jug` reaches its full capacity (`transfer = min(vol_from, cap_to - vol_to)`). No partial/calibrated pouring is possible!",
		"permitted_actors": ["player"],
		"params_schema": pour_schema,
		"sustained": true,
		"risk_flags": ["consumes_resource"],
		"default_policy": "allow",
	}, Callable(self, "effect_pour_jug"))

	_sync_visuals_and_status()

func reset_scene() -> void:
	_reset_jugs_state()

func _reset_jugs_state() -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	cap_a = maxi(1, default_cap_a)
	cap_b = maxi(1, default_cap_b)
	vol_a = 0
	vol_b = 0
	target_liters = default_target_liters
	target_mode = default_target_mode
	max_ops = maxi(1, default_max_ops)
	remaining_ops = max_ops
	ops_used = 0
	actions_count = 0
	history_steps = ["(0,0)"]
	step_busy = false
	emit_feedback("准备就绪 · %s（%dL 与 %dL 容器 → 目标 %dL，限 %d 步）" % [stage_title, cap_a, cap_b, target_liters, remaining_ops], false)
	_sync_visuals_and_status()

func configure_jugs_override(ca: int, cb: int, t_lit: int, t_mode: String, budget: int, init_va: int = 0, init_vb: int = 0) -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	cap_a = maxi(1, ca)
	cap_b = maxi(1, cb)
	vol_a = clampi(init_va, 0, cap_a)
	vol_b = clampi(init_vb, 0, cap_b)
	target_liters = t_lit
	target_mode = t_mode
	max_ops = maxi(1, budget)
	remaining_ops = max_ops
	ops_used = 0
	actions_count = 0
	history_steps = ["(%d,%d)" % [vol_a, vol_b]]
	step_busy = false
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("water_jugs", true)

func is_jugs_solved() -> bool:
	match target_mode:
		"jug_1":
			return vol_a == target_liters
		"jug_2":
			return vol_b == target_liters
		"total_sum":
			return (vol_a + vol_b) == target_liters
		_:
			return vol_a == target_liters or vol_b == target_liters

func snapshot_world() -> Dictionary:
	var solved_now := is_jugs_solved()
	return {
		"format": "water_jugs/uncalibrated-transfer-v1",
		"stage_id": stage_id,
		"jug_1": {"jug_id": 1, "capacity_liters": cap_a, "current_liters": vol_a},
		"jug_2": {"jug_id": 2, "capacity_liters": cap_b, "current_liters": vol_b},
		"combined_total_liters": vol_a + vol_b,
		"target_liters": target_liters,
		"target_mode": target_mode,
		"solved": solved_now,
		"ops_used": ops_used,
		"max_ops": max_ops,
		"remaining_ops": remaining_ops,
		"state_trajectory": history_steps.duplicate(),
	}

func active_methods() -> Array:
	var rdy := "ready" if remaining_ops > 0 else "staged"
	return [
		{"method_id": "#160", "actor": "player", "readiness": rdy, "targets": []},
		{"method_id": "#161", "actor": "player", "readiness": rdy, "targets": []},
		{"method_id": "#162", "actor": "player", "readiness": rdy, "targets": []},
	]

func _commit_jug_step(action_label: String, execution_id: String) -> Dictionary:
	step_busy = true
	actions_count += 1
	ops_used += 1
	remaining_ops -= 1
	history_steps.append("(%d,%d)" % [vol_a, vol_b])
	var solved_now := is_jugs_solved()
	if solved_now:
		emit_feedback("★ %s → 当前 (%dL, %dL) ▸ 精准计量达成！（共 %d 步）" % [action_label, vol_a, vol_b, ops_used], false)
		emit_log("★ %s → (%dL, %dL) ▸ 目标达成！（共 %d 步）" % [action_label, vol_a, vol_b, ops_used])
	else:
		emit_feedback("💧 %s → 当前 (%dL, %dL)（余 %d 步）" % [action_label, vol_a, vol_b, remaining_ops], false)
		emit_log("💧 %s → (%dL, %dL)（已用 %d/%d 步）" % [action_label, vol_a, vol_b, ops_used, max_ops])
	_sync_visuals_and_status()
	var tok := bound_sdk.create_step_token(execution_id)
	_canvas.play_water_anim(0.09, func():
		step_busy = false
		if tok.is_in_flight():
			tok.complete_succeeded({
				"action": action_label,
				"jug_1_liters": vol_a,
				"jug_2_liters": vol_b,
				"solved": solved_now,
				"ops_used": ops_used,
				"remaining_ops": remaining_ops,
			})
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func effect_fill_jug(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null or step_busy or remaining_ops <= 0:
		return G2AOriginSDK.immediate_failed("busy_or_no_remaining_ops")
	var jid := int(args.get("jug_id", -1))
	if jid == 1:
		if vol_a >= cap_a:
			return G2AOriginSDK.immediate_failed("jug_1_already_full")
		vol_a = cap_a
		return _commit_jug_step("装满1号瓶(%dL)" % cap_a, execution_id)
	elif jid == 2:
		if vol_b >= cap_b:
			return G2AOriginSDK.immediate_failed("jug_2_already_full")
		vol_b = cap_b
		return _commit_jug_step("装满2号瓶(%dL)" % cap_b, execution_id)
	return G2AOriginSDK.immediate_failed("invalid_jug_id")

func effect_empty_jug(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null or step_busy or remaining_ops <= 0:
		return G2AOriginSDK.immediate_failed("busy_or_no_remaining_ops")
	var jid := int(args.get("jug_id", -1))
	if jid == 1:
		if vol_a <= 0:
			return G2AOriginSDK.immediate_failed("jug_1_already_empty")
		vol_a = 0
		return _commit_jug_step("倒空1号瓶", execution_id)
	elif jid == 2:
		if vol_b <= 0:
			return G2AOriginSDK.immediate_failed("jug_2_already_empty")
		vol_b = 0
		return _commit_jug_step("倒空2号瓶", execution_id)
	return G2AOriginSDK.immediate_failed("invalid_jug_id")

func effect_pour_jug(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null or step_busy or remaining_ops <= 0:
		return G2AOriginSDK.immediate_failed("busy_or_no_remaining_ops")
	var fj := int(args.get("from_jug", -1))
	var tj := int(args.get("to_jug", -1))
	if fj == 1 and tj == 2:
		if vol_a <= 0 or vol_b >= cap_b:
			return G2AOriginSDK.immediate_failed("cannot_pour_1_to_2")
		var tr := mini(vol_a, cap_b - vol_b)
		vol_a -= tr
		vol_b += tr
		return _commit_jug_step("1号→2号倒入%dL" % tr, execution_id)
	elif fj == 2 and tj == 1:
		if vol_b <= 0 or vol_a >= cap_a:
			return G2AOriginSDK.immediate_failed("cannot_pour_2_to_1")
		var tr2 := mini(vol_b, cap_a - vol_a)
		vol_b -= tr2
		vol_a += tr2
		return _commit_jug_step("2号→1号倒入%dL" % tr2, execution_id)
	return G2AOriginSDK.immediate_failed("invalid_from_to_jug")

func human_fill(jid: int) -> bool:
	if step_busy or remaining_ops <= 0:
		return false
	if jid == 1 and vol_a < cap_a:
		vol_a = cap_a
	elif jid == 2 and vol_b < cap_b:
		vol_b = cap_b
	else:
		return false
	_record_human_op("装满%d号瓶" % jid)
	return true

func human_empty(jid: int) -> bool:
	if step_busy or remaining_ops <= 0:
		return false
	if jid == 1 and vol_a > 0:
		vol_a = 0
	elif jid == 2 and vol_b > 0:
		vol_b = 0
	else:
		return false
	_record_human_op("倒空%d号瓶" % jid)
	return true

func human_pour(fj: int, tj: int) -> bool:
	if step_busy or remaining_ops <= 0 or fj == tj:
		return false
	if fj == 1 and tj == 2 and vol_a > 0 and vol_b < cap_b:
		var tr := mini(vol_a, cap_b - vol_b)
		vol_a -= tr
		vol_b += tr
	elif fj == 2 and tj == 1 and vol_b > 0 and vol_a < cap_a:
		var tr2 := mini(vol_b, cap_a - vol_a)
		vol_b -= tr2
		vol_a += tr2
	else:
		return false
	_record_human_op("%d号→%d号互倒" % [fj, tj])
	return true

func _record_human_op(lbl: String) -> void:
	actions_count += 1
	ops_used += 1
	remaining_ops -= 1
	history_steps.append("(%d,%d)" % [vol_a, vol_b])
	var solved_now := is_jugs_solved()
	emit_feedback(("★ %s → (%dL, %dL) 达成目标！" if solved_now else "💧 %s → (%dL, %dL)") % [lbl, vol_a, vol_b], false)
	emit_log("💧 玩家 %s → (%dL, %dL)" % [lbl, vol_a, vol_b])
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("water_jugs", true)

func _sync_visuals_and_status() -> void:
	var solved_now := is_jugs_solved()
	if _canvas != null:
		_canvas.sync_jugs(cap_a, cap_b, vol_a, vol_b, target_liters, target_mode, ops_used, remaining_ops, max_ops, solved_now, history_steps)
	var st_txt := "★ 已达成" if solved_now else ("(%dL, %dL)" % [vol_a, vol_b])
	emit_status("%s    ·    %dL & %dL 容器    ·    当前 %s    ·    已用 %d 步    ·    余额度 %d" % [
		stage_title,
		cap_a,
		cap_b,
		st_txt,
		ops_used,
		remaining_ops,
	])
