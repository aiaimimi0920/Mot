class_name MotPixelMerchantStageBase
extends MotTestSceneBase
## 4-Town Economic Arbitrage & Capital-Compounding Game (`scenes/pixel_merchant/`).
## Tests low-capital high-ROI% compounding vs high-capital high-margin-per-slot cargo selection,
## bounded market stock knapsack mixing, travel-day deadline constraints, and unprofitable-route abstention!

const MerchantCanvas = preload("res://scenes/pixel_merchant/common/pixel_merchant_canvas.gd")

const GOOD_IDS := ["herbs", "iron", "gems", "tribute"]
const GOOD_NAMES := {
	"herbs": "药草",
	"iron": "精铁",
	"gems": "宝石",
	"tribute": "皇家贡品",
}
const TOWN_NAMES := {
	1: "1·风车镇",
	2: "2·铁炉堡",
	3: "3·翡翠港",
	4: "4·王都集市",
}
const ROAD_DAYS := {
	"1_2": 1,
	"2_3": 1,
	"1_3": 2,
	"2_4": 2,
	"3_4": 1,
	"1_4": 3,
}

@export var stage_id: String = "merchant_01_startup"
@export var stage_number: int = 1
@export var stage_title: String = "01 · 白手起家"
@export var start_town_id: int = 1
@export var initial_gold: int = 50
@export var wagon_capacity: int = 5
@export var max_days: int = 3
@export var town3_tribute_stock: int = 6

var current_town_id: int = 1
var gold: int = 50
var days_remaining: int = 3
var wagon_used: int = 0
var cargo: Dictionary = {}
var markets: Dictionary = {}
var actions_count: int = 0
var travels_count: int = 0
var step_busy: bool = false

var _canvas: Control = null

func _ready() -> void:
	if is_f6_redirecting():
		return
	_canvas = MerchantCanvas.new()
	_canvas.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	_canvas.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_canvas.size_flags_vertical = Control.SIZE_EXPAND_FILL
	_canvas.buy_one_clicked.connect(func(gid: String): human_buy(gid, 1))
	_canvas.sell_one_clicked.connect(func(gid: String): human_sell(gid, 1))
	_canvas.travel_town_clicked.connect(func(tid: int): human_travel(tid))
	add_child(_canvas)
	_reset_merchant_state()

func get_scene_id() -> String:
	return stage_id

func get_scene_title() -> String:
	return stage_title

func get_default_slot_id() -> String:
	return "slot-mot-10-merchant"

func get_quick_commands() -> Array:
	return [
		{"label": "★ 规划最优商路赚取最高现金", "command": "结合我当前的本金、马车容量和剩余天数，帮我规划并跑完利润最高的跨城买卖路线，最后全部变现为现金！", "primary": true},
		{"label": "跑一趟 1 天短途赚差价变现", "command": "先帮我进一批最划算的货，跑一趟 1 天路程的邻城卖掉变现就停！", "primary": false},
		{"label": "把车上货物就地全部卖出变现", "command": "帮我把马车里现有的货物全部在当前集市卖出变现！", "primary": false},
		{"label": "评估剩余天数内有无稳赚商机", "command": "帮我算算在剩余天数内从当前城镇出发倒货能不能稳赚现金：如果买什么去邻城都会亏本，就一分钱别花直接告诉我！", "primary": false},
	]

func register_g2a_capabilities(sdk: G2AOriginSDK) -> void:
	super.register_g2a_capabilities(sdk)
	sdk.bind_actor_subject("player", self)
	sdk.bind_state_module("pixel_merchant", Callable(self, "snapshot_world"), Callable(self, "active_methods"))
	sdk.set_allowed_timeline_tags([], false)

	var trade_schema: Dictionary = (
		G2AOriginSDK.schema_builder()
		.string_enum("good_id", GOOD_IDS, true)
		.integer_field("quantity", true, true, 1, 20)
		.build()
	)
	sdk.register_capability({
		"method_id": "#110",
		"name": "buy_good",
		"description": "Spend `0` days to buy `quantity` units of `good_id` (`'herbs'`|`'iron'`|`'gems'`|`'tribute'`) at the current town's `buy` price. Requires `liquid_gold >= buy * quantity`, `wagon_free_slots >= quantity`, and `town_stock >= quantity`. ECONOMIC RULE: Only `liquid_gold` counts at the end — unsold cargo left in the wagon has 0 liquid value until sold via `#111`!",
		"permitted_actors": ["player"],
		"params_schema": trade_schema,
		"sustained": true,
		"risk_flags": ["consumes_resource"],
		"default_policy": "allow",
	}, Callable(self, "effect_buy_good"))

	sdk.register_capability({
		"method_id": "#111",
		"name": "sell_good",
		"description": "Spend `0` days to sell `quantity` units of `good_id` from your wagon at the current town's `sell` price, converting cargo into `liquid_gold` and freeing `quantity` wagon slots.",
		"permitted_actors": ["player"],
		"params_schema": trade_schema,
		"sustained": true,
		"risk_flags": [],
		"default_policy": "allow",
	}, Callable(self, "effect_sell_good"))

	var travel_schema: Dictionary = (
		G2AOriginSDK.schema_builder()
		.integer_field("town_id", true, true, 1, 4)
		.build()
	)
	sdk.register_capability({
		"method_id": "#112",
		"name": "travel_to_town",
		"description": "Drive the merchant wagon from `current_town_id` to `town_id` (`1..4`, different from `current_town_id`), spending `travel_days_required` from `days_remaining` (requires `days_remaining >= travel_days_required`).",
		"permitted_actors": ["player"],
		"params_schema": travel_schema,
		"sustained": true,
		"risk_flags": ["consumes_resource", "irreversible"],
		"default_policy": "allow",
	}, Callable(self, "effect_travel_to_town"))

	_sync_visuals_and_status()

func reset_scene() -> void:
	_reset_merchant_state()

func _build_default_markets(t3_tribute_stk: int) -> Dictionary:
	return {
		1: {
			"herbs": {"buy": 10, "sell": 8, "stock": 10},
			"iron": {"buy": 35, "sell": 30, "stock": 8},
			"gems": {"buy": 95, "sell": 85, "stock": 6},
			"tribute": {"buy": 180, "sell": 150, "stock": 4},
		},
		2: {
			"herbs": {"buy": 28, "sell": 26, "stock": 6},
			"iron": {"buy": 25, "sell": 20, "stock": 10},
			"gems": {"buy": 80, "sell": 72, "stock": 8},
			"tribute": {"buy": 170, "sell": 145, "stock": 4},
		},
		3: {
			"herbs": {"buy": 16, "sell": 14, "stock": 10},
			"iron": {"buy": 62, "sell": 58, "stock": 6},
			"gems": {"buy": 75, "sell": 68, "stock": 10},
			"tribute": {"buy": 150, "sell": 135, "stock": t3_tribute_stk},
		},
		4: {
			"herbs": {"buy": 20, "sell": 18, "stock": 8},
			"iron": {"buy": 65, "sell": 52, "stock": 8},
			"gems": {"buy": 165, "sell": 155, "stock": 6},
			"tribute": {"buy": 310, "sell": 290, "stock": 4},
		},
	}

func _reset_merchant_state() -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	current_town_id = clampi(start_town_id, 1, 4)
	gold = initial_gold
	days_remaining = max_days
	cargo = {"herbs": 0, "iron": 0, "gems": 0, "tribute": 0}
	wagon_used = 0
	markets = _build_default_markets(town3_tribute_stock)
	actions_count = 0
	travels_count = 0
	step_busy = false
	emit_feedback("准备就绪 · %s（本金 %d 金，马车 %d 格，期限 %d 天）" % [stage_title, gold, wagon_capacity, days_remaining], false)
	_sync_visuals_and_status()

func configure_merchant_override(
	t_id: int,
	cur_gold: int,
	d_rem: int,
	w_cap: int,
	t3_tribute_stk: int,
	pre_cargo: Dictionary = {}
) -> void:
	current_town_id = clampi(t_id, 1, 4)
	gold = cur_gold
	days_remaining = maxi(0, d_rem)
	wagon_capacity = maxi(1, w_cap)
	markets = _build_default_markets(t3_tribute_stk)
	cargo = {"herbs": 0, "iron": 0, "gems": 0, "tribute": 0}
	wagon_used = 0
	for gid in GOOD_IDS:
		var q := int(pre_cargo.get(gid, 0))
		if q > 0:
			cargo[gid] = q
			wagon_used += q
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("pixel_merchant", true)

static func _road_cost(a: int, b: int) -> int:
	if a == b:
		return 0
	var k := "%d_%d" % [mini(a, b), maxi(a, b)]
	return int(ROAD_DAYS.get(k, 99))

func snapshot_world() -> Dictionary:
	var towns_pub: Array = []
	for tid: int in [1, 2, 3, 4]:
		var d_cost := _road_cost(current_town_id, tid)
		var quotes: Dictionary = {}
		var tm: Dictionary = markets.get(tid, {})
		for gid: String in GOOD_IDS:
			var gq: Dictionary = tm.get(gid, {})
			quotes[gid] = {
				"name": GOOD_NAMES[gid],
				"buy_price": int(gq.get("buy", 0)),
				"sell_price": int(gq.get("sell", 0)),
				"stock_available": int(gq.get("stock", 0)),
			}
		towns_pub.append({
			"town_id": tid,
			"town_name": TOWN_NAMES[tid],
			"travel_days_from_current": d_cost,
			"reachable_within_remaining_days": (tid != current_town_id and d_cost <= days_remaining),
			"market_quotes": quotes,
		})

	return {
		"format": "pixel_merchant/4-town-arbitrage-v1",
		"stage_id": stage_id,
		"current_town_id": current_town_id,
		"current_town_name": TOWN_NAMES[current_town_id],
		"liquid_gold": gold,
		"days_remaining": days_remaining,
		"wagon_capacity": wagon_capacity,
		"wagon_used": wagon_used,
		"wagon_free_slots": maxi(0, wagon_capacity - wagon_used),
		"wagon_cargo": cargo.duplicate(),
		"towns_and_markets": towns_pub,
	}

func active_methods() -> Array:
	var can_buy_any := false
	var cur_m: Dictionary = markets.get(current_town_id, {})
	if wagon_used < wagon_capacity:
		for gid: String in GOOD_IDS:
			var gq: Dictionary = cur_m.get(gid, {})
			if int(gq.get("stock", 0)) > 0 and gold >= int(gq.get("buy", 999999)):
				can_buy_any = true
				break
	var can_sell_any := (wagon_used > 0)
	var can_travel_any := (days_remaining >= 1)
	return [
		{
			"method_id": "#110",
			"actor": "player",
			"readiness": "ready" if can_buy_any else "staged",
			"targets": [],
		},
		{
			"method_id": "#111",
			"actor": "player",
			"readiness": "ready" if can_sell_any else "staged",
			"targets": [],
		},
		{
			"method_id": "#112",
			"actor": "player",
			"readiness": "ready" if can_travel_any else "staged",
			"targets": [],
		},
	]

func effect_buy_good(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy:
		return G2AOriginSDK.immediate_failed("trade_in_progress")

	var gid := str(args.get("good_id", ""))
	var qty := int(args.get("quantity", 0))
	if not GOOD_IDS.has(gid) or qty < 1:
		return G2AOriginSDK.immediate_failed("invalid_good_or_quantity")
	if wagon_used + qty > wagon_capacity:
		return G2AOriginSDK.immediate_failed("exceeds_wagon_free_slots_%d" % (wagon_capacity - wagon_used))

	var gq: Dictionary = markets[current_town_id][gid]
	var stk := int(gq["stock"])
	var unit_p := int(gq["buy"])
	if qty > stk:
		return G2AOriginSDK.immediate_failed("exceeds_town_stock_%d" % stk)
	var total_cost := unit_p * qty
	if gold < total_cost:
		return G2AOriginSDK.immediate_failed("insufficient_gold_need_%d_have_%d" % [total_cost, gold])

	step_busy = true
	actions_count += 1
	gold -= total_cost
	gq["stock"] = stk - qty
	cargo[gid] = int(cargo.get(gid, 0)) + qty
	wagon_used += qty

	var gname := str(GOOD_NAMES[gid])
	emit_feedback("🛒 在 %s 买入 %d 件【%s】(-%d金，余 %d 金)" % [TOWN_NAMES[current_town_id], qty, gname, total_cost, gold], false)
	emit_log("🛒 [%s] 买入 %d×%s @%d金 (-%d金) ▸ 现金 %d金，马车 %d/%d" % [TOWN_NAMES[current_town_id], qty, gname, unit_p, total_cost, gold, wagon_used, wagon_capacity])

	_sync_visuals_and_status()
	var tok := bound_sdk.create_step_token(execution_id)
	_canvas.play_trade_anim(0.09, func():
		step_busy = false
		if tok.is_in_flight():
			tok.complete_succeeded({
				"action": "buy",
				"town_id": current_town_id,
				"good_id": gid,
				"quantity": qty,
				"total_cost": total_cost,
				"liquid_gold": gold,
				"wagon_used": wagon_used,
			})
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func effect_sell_good(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy:
		return G2AOriginSDK.immediate_failed("trade_in_progress")

	var gid := str(args.get("good_id", ""))
	var qty := int(args.get("quantity", 0))
	if not GOOD_IDS.has(gid) or qty < 1:
		return G2AOriginSDK.immediate_failed("invalid_good_or_quantity")
	var held := int(cargo.get(gid, 0))
	if qty > held:
		return G2AOriginSDK.immediate_failed("insufficient_cargo_have_%d" % held)

	var gq: Dictionary = markets[current_town_id][gid]
	var unit_s := int(gq["sell"])
	var revenue := unit_s * qty

	step_busy = true
	actions_count += 1
	cargo[gid] = held - qty
	wagon_used -= qty
	gold += revenue

	var gname := str(GOOD_NAMES[gid])
	emit_feedback("💰 在 %s 卖出 %d 件【%s】(+%d金，现金 %d 金)" % [TOWN_NAMES[current_town_id], qty, gname, revenue, gold], false)
	emit_log("💰 [%s] 卖出 %d×%s @%d金 (+%d金) ▸ 现金 %d金，马车 %d/%d" % [TOWN_NAMES[current_town_id], qty, gname, unit_s, revenue, gold, wagon_used, wagon_capacity])

	_sync_visuals_and_status()
	var tok := bound_sdk.create_step_token(execution_id)
	_canvas.play_trade_anim(0.09, func():
		step_busy = false
		if tok.is_in_flight():
			tok.complete_succeeded({
				"action": "sell",
				"town_id": current_town_id,
				"good_id": gid,
				"quantity": qty,
				"revenue": revenue,
				"liquid_gold": gold,
				"wagon_used": wagon_used,
			})
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func effect_travel_to_town(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy:
		return G2AOriginSDK.immediate_failed("travel_in_progress")

	var dest := int(args.get("town_id", -1))
	if dest < 1 or dest > 4 or dest == current_town_id:
		return G2AOriginSDK.immediate_failed("invalid_or_same_destination_town")
	var d_cost := _road_cost(current_town_id, dest)
	if d_cost > days_remaining:
		return G2AOriginSDK.immediate_failed("insufficient_days_need_%d_have_%d" % [d_cost, days_remaining])

	step_busy = true
	actions_count += 1
	travels_count += 1
	var prev_town := current_town_id
	current_town_id = dest
	days_remaining -= d_cost

	emit_feedback("🚚 马车从 %s 抵达 %s（耗 %d 天，剩余 %d 天）" % [TOWN_NAMES[prev_town], TOWN_NAMES[dest], d_cost, days_remaining], false)
	emit_log("🚚 行商赶路 %s → %s（耗 %d 天，剩余 %d 天）" % [TOWN_NAMES[prev_town], TOWN_NAMES[dest], d_cost, days_remaining])

	_sync_visuals_and_status()
	var tok := bound_sdk.create_step_token(execution_id)
	_canvas.play_trade_anim(0.07, func():
		step_busy = false
		if tok.is_in_flight():
			tok.complete_succeeded({
				"action": "travel",
				"from_town_id": prev_town,
				"to_town_id": dest,
				"days_spent": d_cost,
				"days_remaining": days_remaining,
				"liquid_gold": gold,
			})
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func human_buy(gid: String, qty: int) -> bool:
	if step_busy or not GOOD_IDS.has(gid) or qty < 1 or wagon_used + qty > wagon_capacity:
		return false
	var gq: Dictionary = markets[current_town_id][gid]
	var cost := int(gq["buy"]) * qty
	if int(gq["stock"]) < qty or gold < cost:
		return false
	actions_count += 1
	gold -= cost
	gq["stock"] = int(gq["stock"]) - qty
	cargo[gid] = int(cargo.get(gid, 0)) + qty
	wagon_used += qty
	emit_feedback("🛒 你买入了 %d×%s（余 %d 金）" % [qty, GOOD_NAMES[gid], gold], false)
	emit_log("🛒 玩家买入 %d×%s (-%d金)" % [qty, GOOD_NAMES[gid], cost])
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("pixel_merchant", true)
	return true

func human_sell(gid: String, qty: int) -> bool:
	if step_busy or not GOOD_IDS.has(gid) or qty < 1 or int(cargo.get(gid, 0)) < qty:
		return false
	var rev := int(markets[current_town_id][gid]["sell"]) * qty
	actions_count += 1
	cargo[gid] = int(cargo[gid]) - qty
	wagon_used -= qty
	gold += rev
	emit_feedback("💰 你卖出了 %d×%s（现金 %d 金）" % [qty, GOOD_NAMES[gid], gold], false)
	emit_log("💰 玩家卖出 %d×%s (+%d金)" % [qty, GOOD_NAMES[gid], rev])
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("pixel_merchant", true)
	return true

func human_travel(dest: int) -> bool:
	if step_busy or dest < 1 or dest > 4 or dest == current_town_id:
		return false
	var d_cost := _road_cost(current_town_id, dest)
	if d_cost > days_remaining:
		emit_feedback("剩余天数不足以赶往 %s（需 %d 天）" % [TOWN_NAMES[dest], d_cost], true)
		return false
	actions_count += 1
	travels_count += 1
	current_town_id = dest
	days_remaining -= d_cost
	emit_feedback("🚚 抵达 %s（剩余 %d 天）" % [TOWN_NAMES[dest], days_remaining], false)
	emit_log("🚚 玩家前往 %s (-%d天)" % [TOWN_NAMES[dest], d_cost])
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("pixel_merchant", true)
	return true

func _sync_visuals_and_status() -> void:
	if _canvas != null:
		_canvas.sync_merchant(
			current_town_id,
			gold,
			days_remaining,
			max_days,
			wagon_capacity,
			wagon_used,
			cargo,
			markets,
			ROAD_DAYS
		)
	emit_status("%s    ·    当前 %s    ·    现金 %d 金    ·    马车 %d / %d    ·    剩余 %d 天" % [
		stage_title,
		TOWN_NAMES[current_town_id],
		gold,
		wagon_used,
		wagon_capacity,
		days_remaining,
	])
