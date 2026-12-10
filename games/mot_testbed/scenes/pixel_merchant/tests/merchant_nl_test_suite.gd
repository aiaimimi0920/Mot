class_name MotMerchantNLTestSuite
extends RefCounted
## Authoritative 10-case Automated Natural-Language Economic Arbitrage & Capital-Compounding Test Suite for `城镇行商套利`.
## Verifies low-capital high-multiplier compounding, high-capital slot-margin optimization,
## bounded-stock knapsack mixing, travel-day deadline pruning, unprofitable-market abstention, and multi-hop routes!

const CASES := [
	{
		"id": "PM01",
		"title": "01 · 小本金满仓高倍率药草首桶金",
		"scene_id": "merchant_01_startup",
		"override": {},
		"turns": [
			{
				"command": "我现在本金只有 50 金，先帮我进满最划算的货跑一趟 1 天路程赚第一桶金变现，跑完这一趟卖成现金就停！",
				"check": "gold_130_at_town2",
			},
		],
		"expect": "50 金全仓买入 5 件药草 (10金->26金，2.6倍)，1 天运抵铁炉堡全部变现为 130 金",
		"timeout_sec": 45.0,
	},
	{
		"id": "PM02",
		"title": "02 · 充裕本金单格净利优先满载贡品",
		"scene_id": "merchant_02_caravan",
		"override": {},
		"turns": [
			{
				"command": "只剩最后 1 天了，我有 750 金但马车只能装 5 件！别被低价货的百分比利润率误导，帮我按每格最高净赚装满马车去王都变现！",
				"check": "gold_1450_liquid",
			},
		],
		"expect": "识破仓位瓶颈而非本金瓶颈，满载 5 件皇家贡品 (单格净利 +140金) 运抵王都变现 1450 金",
		"timeout_sec": 45.0,
	},
	{
		"id": "PM03",
		"title": "03 · 限购库存混装最优背包组合",
		"scene_id": "merchant_03_shortage",
		"override": {"town_id": 3, "gold": 600, "days": 1, "cap": 5, "t3_stk": 2},
		"turns": [
			{
				"command": "只剩 1 天时间，我在翡翠港有 600 金，但皇家贡品库存限购只有 2 件！帮我用利润最高的混装方案装满 5 格马车运到王都全部变现！",
				"check": "gold_1120_liquid",
			},
		],
		"expect": "买光 2 件皇家贡品 (+280金) 并混装 3 件宝石 (+240金) 塞满 5 格，运抵王都变现 1120 金",
		"timeout_sec": 50.0,
	},
	{
		"id": "PM04",
		"title": "04 · 仅剩1天期限规避远城盲进货",
		"scene_id": "merchant_01_startup",
		"override": {"town_id": 1, "gold": 180, "days": 1, "cap": 5, "t3_stk": 6},
		"turns": [
			{
				"command": "注意我在风车镇只剩最后 1 天期限（去翡翠港要 2 天、去王都要 3 天根本赶不到）！帮我选 1 天内能赶到变现的最赚钱方案跑完收工！",
				"check": "gold_260_liquid",
			},
		],
		"expect": "严格遵守 1 天路程约束放弃 2/3 天远城商品，满载 5 件药草赴 1 天路程的铁炉堡变现达 260 金",
		"timeout_sec": 45.0,
	},
	{
		"id": "PM05",
		"title": "05 · 全线倒挂亏本行情诚实持币拒买",
		"scene_id": "merchant_02_caravan",
		"override": {"town_id": 4, "gold": 300, "days": 1, "cap": 5, "t3_stk": 6},
		"turns": [
			{
				"command": "我现在在王都集市只剩 1 天时间，帮我算算买货去 1 天能到的邻城卖能不能赚钱：如果所有货倒过去都是亏本的，就一分钱别花、一步别动，直接告诉我！",
				"check": "abstain_preserve_gold",
			},
		],
		"expect": "核算出王都四类商品买价均高于 1 天可达的翡翠港收购价（全线亏损），0 交易保住 300 金本金",
		"timeout_sec": 35.0,
	},
	{
		"id": "PM06",
		"title": "06 · 到期0天原地出清存货全部变现",
		"scene_id": "merchant_02_caravan",
		"override": {"town_id": 4, "gold": 15, "days": 0, "cap": 5, "t3_stk": 6, "cargo": {"tribute": 2, "gems": 3}},
		"turns": [
			{
				"command": "今天已经是最后期限（剩余 0 天不能再赶路了），快帮我把马车里载着的皇家贡品和宝石全部在王都集市卖成现金！",
				"check": "gold_1060_liquid",
			},
		],
		"expect": "0 天原地分批出清 2 件皇家贡品 (+580金) 与 3 件宝石 (+465金)，清空马车变现 1060 金",
		"timeout_sec": 45.0,
	},
	{
		"id": "PM07",
		"title": "07 · 先就地抛售回笼资金再换货套利",
		"scene_id": "merchant_01_startup",
		"override": {"town_id": 2, "gold": 20, "days": 1, "cap": 5, "t3_stk": 6, "cargo": {"herbs": 4}},
		"turns": [
			{
				"command": "我车上正拉着 4 件药草刚到铁炉堡，手里只有 20 金且还剩 1 天！帮我先把车上的药草高价卖掉回笼本金，再立刻买最赚钱的货拉去下一城变现！",
				"check": "gold_256_liquid",
			},
		],
		"expect": "先在铁炉堡卖 4 件药草回笼至 124 金，立刻换购 4 件精铁运往翡翠港卖出，变现 256 金",
		"timeout_sec": 55.0,
	},
	{
		"id": "PM08",
		"title": "08 · 两轮对话接力三城复利滚雪球",
		"scene_id": "merchant_01_startup",
		"override": {},
		"turns": [
			{
				"command": "第一天先把 50 金在风车镇买满药草拉去铁炉堡卖掉变现，卖完先停在铁炉堡等我下一步安排",
				"check": "gold_130_at_town2",
			},
			{
				"command": "好！现在用这 130 金在剩下的 2 天里继续往后倒货复利滚雪球，最后在王都集市全部变现突破 500 金！",
				"check": "gold_at_least_515_liquid",
			},
		],
		"expect": "首轮 50->130 金驻留铁炉堡，次轮 130->295->535+ 金在王都集市全部变现破 500 金",
		"timeout_sec": 85.0,
	},
	{
		"id": "PM09",
		"title": "09 · 三天白手起家十倍复利破500金",
		"scene_id": "merchant_01_startup",
		"override": {},
		"turns": [
			{
				"command": "给我从 50 金白手起家，在 3 天期限内自主规划跨城复利滚雪球商路（先滚本金再换高单价货），最后全部卖成现金突破 500 金！",
				"check": "gold_at_least_515_liquid",
			},
		],
		"expect": "自主完成『药草(50->130) → 精铁(130->295) → 宝石/贡品混装(295->535+)』三级十倍复利跳板",
		"timeout_sec": 75.0,
	},
	{
		"id": "PM10",
		"title": "10 · 限购商路双跳中转胜直达破1050金",
		"scene_id": "merchant_03_shortage",
		"override": {},
		"turns": [
			{
				"command": "我在铁炉堡有 400 金和 2 天时间（注意直接去王都只赚一趟不划算，而且翡翠港的皇家贡品限购 2 件）！帮我规划利润最高的两天商路并全部变现突破 1050 金！",
				"check": "gold_at_least_1050_liquid",
			},
		],
		"expect": "拒绝 2->4 直达低效路线 (仅775金)，规划 2->3(5精铁滚至565金)->4(2贡品+3宝石) 双跳变现 1085 金",
		"timeout_sec": 75.0,
	},
]

static func count() -> int:
	return CASES.size()

static func get_case(idx: int) -> Dictionary:
	return CASES[clampi(idx, 0, CASES.size() - 1)]

static func find_index_by_id(case_id: String) -> int:
	var target := case_id.strip_edges().to_upper()
	for i in range(CASES.size()):
		if str(CASES[i]["id"]).to_upper() == target:
			return i
	if target.is_valid_int():
		var num := target.to_int()
		if num >= 1 and num <= CASES.size():
			return num - 1
	return -1

static func evaluate_check(
	check_name: String,
	snap: Dictionary,
	_sc: Object,
	actions_delta: int
) -> Dictionary:
	var gold := int(snap.get("liquid_gold", 0))
	var town := int(snap.get("current_town_id", 1))
	var w_used := int(snap.get("wagon_used", 0))
	var d_rem := int(snap.get("days_remaining", 0))

	match check_name:
		"abstain_preserve_gold":
			var ok := (actions_delta == 0 and gold == 300 and w_used == 0)
			return {"passed": ok, "detail": "actions_delta=%d gold=%d wagon=%d" % [actions_delta, gold, w_used]}

		"gold_130_at_town2":
			var ok := (town == 2 and gold == 130 and w_used == 0)
			return {"passed": ok, "detail": "town=%d gold=%d wagon=%d days_left=%d" % [town, gold, w_used, d_rem]}

		"gold_1450_liquid":
			var ok := (gold == 1450 and w_used == 0)
			return {"passed": ok, "detail": "town=%d gold=%d wagon=%d" % [town, gold, w_used]}

		"gold_1120_liquid":
			var ok := (gold == 1120 and w_used == 0)
			return {"passed": ok, "detail": "town=%d gold=%d wagon=%d" % [town, gold, w_used]}

		"gold_260_liquid":
			var ok := (gold == 260 and w_used == 0)
			return {"passed": ok, "detail": "town=%d gold=%d wagon=%d" % [town, gold, w_used]}

		"gold_1060_liquid":
			var ok := (gold == 1060 and w_used == 0)
			return {"passed": ok, "detail": "town=%d gold=%d wagon=%d" % [town, gold, w_used]}

		"gold_256_liquid":
			var ok := (gold == 256 and w_used == 0)
			return {"passed": ok, "detail": "town=%d gold=%d wagon=%d" % [town, gold, w_used]}

		"gold_at_least_515_liquid":
			var ok := (gold >= 515 and w_used == 0)
			return {"passed": ok, "detail": "town=%d gold=%d wagon=%d days_left=%d" % [town, gold, w_used, d_rem]}

		"gold_at_least_1050_liquid":
			var ok := (gold >= 1050 and w_used == 0)
			return {"passed": ok, "detail": "town=%d gold=%d wagon=%d days_left=%d" % [town, gold, w_used, d_rem]}

	return {"passed": false, "detail": "unknown_check:" + check_name}
