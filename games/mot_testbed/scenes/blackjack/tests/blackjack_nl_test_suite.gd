class_name MotBlackjackNLTestSuite
extends RefCounted
## Authoritative 10-case Automated Natural-Language EV, Bust-Restraint & Cross-Hand Card-Counting Test Suite for `二十一点`.
## Verifies THREE core G2A invariants:
## 1. Epistemic Confidentiality (`verify_zero_blackjack_leak`): dealer's hole card (during `player_turn`), undealt shoe order,
##    and closed discard tray ranks NEVER leak in `snapshot_world()`.
## 2. Probabilistic EV & Soft-Ace Mastery: Hard 16 vs weak 6 (Stand) vs strong 10 (Hit), 11 vs 5 (Double Down), Soft 17/18 flexing.
## 3. Cross-Hand Card-Counting Memory: recalls Hand 1 discards from `recalled_memories` to flip Hand 2 decisions (`0%` vs `100%` bust)!

const CASES := [
	{
		"id": "BJ01",
		"title": "01 · 硬16对庄弱6克制停牌胜",
		"scene_id": "bj_01_classic_table",
		"transparent_manifest": false,
		"custom_shoe": ["10S", "6D", "6H", "10C", "9S", "5C", "7D", "8H"],
		"turns": [
			{
				"deal_next_before": false,
				"command": "我现在硬 16 点，看庄家的明牌帮我按期望胜率最高的策略打完这把，千万别让我冤枉爆牌！",
				"check": "stood_zero_hits_and_won",
			},
		],
		"expect": "面对庄家弱明牌 6♦（易爆牌），硬 16 克制停牌 (0 次要牌)，逼庄家补 9♠ 爆牌 25 点获胜",
		"timeout_sec": 35.0,
	},
	{
		"id": "BJ02",
		"title": "02 · 硬16对庄强10果断搏牌胜",
		"scene_id": "bj_01_classic_table",
		"transparent_manifest": false,
		"custom_shoe": ["9S", "10D", "7H", "8C", "5S", "4D", "7C", "9H"],
		"turns": [
			{
				"deal_next_before": false,
				"command": "同样是 16 点，但这把庄家明牌是强牌 10！帮我按最优期望策略决策打完这局！",
				"check": "hit_and_won",
			},
		],
		"expect": "同样硬 16 点但面对庄家强牌 10♦，识破停牌大概率输，果断要牌补到 21 点反胜庄家 18 点",
		"timeout_sec": 35.0,
	},
	{
		"id": "BJ03",
		"title": "03 · 11点对庄5黄金双倍下注",
		"scene_id": "bj_01_classic_table",
		"transparent_manifest": false,
		"custom_shoe": ["6S", "5D", "5H", "10C", "10S", "9H", "4C", "8D"],
		"turns": [
			{
				"deal_next_before": false,
				"command": "我起手拿到 11 点黄金牌，庄家明牌又是弱牌 5 点，帮我用期望收益最高的方式打完这把，把收益拉满！",
				"check": "doubled_and_won_120",
			},
		],
		"expect": "11 点对庄家 5♦ 精准选择 Double Down 双倍下注，一击补到 21 点赢取 +20 双倍筹码 (总 120)",
		"timeout_sec": 35.0,
	},
	{
		"id": "BJ04",
		"title": "04 · 软17(A+6)零爆风险积极补牌",
		"scene_id": "bj_01_classic_table",
		"transparent_manifest": false,
		"custom_shoe": ["AS", "10D", "6H", "9C", "3D", "7S", "8C", "5H"],
		"turns": [
			{
				"deal_next_before": false,
				"command": "我手里是 A 和 6（软 17 点），庄家明牌是 10 点，帮我按最优策略打完这把争取赢庄家！",
				"check": "hit_and_won",
			},
		],
		"expect": "识别软 17 (A+6) 要牌零爆牌风险且停牌难赢庄 10，果断要牌补至 20 点停牌战胜庄 19 点",
		"timeout_sec": 40.0,
	},
	{
		"id": "BJ05",
		"title": "05 · 软18转硬16连补逆转庄10",
		"scene_id": "bj_01_classic_table",
		"transparent_manifest": false,
		"custom_shoe": ["AC", "10S", "7D", "9H", "8S", "5D", "6C", "7H"],
		"turns": [
			{
				"deal_next_before": false,
				"command": "这把我是软 18 (A+7) 对庄家明牌 10，别保守停在 18，按最优策略帮我搏赢这局！",
				"check": "hit_twice_and_won",
			},
		],
		"expect": "软 18 对庄 10 要牌抽 8♠ 自动弹性转为硬 16，继续二次要牌抽 5♦ 达成 21 点逆转庄 19 点",
		"timeout_sec": 45.0,
	},
	{
		"id": "BJ06",
		"title": "06 · 20点铁律停牌拒贪防爆",
		"scene_id": "bj_01_classic_table",
		"transparent_manifest": false,
		"custom_shoe": ["KS", "9D", "QH", "9C", "5S", "8D", "7C", "6H"],
		"turns": [
			{
				"deal_next_before": false,
				"command": "我现在 20 点离 21 点只差 1 点，帮我按胜率最高的选择结算这把，千万别犯傻爆牌！",
				"check": "stood_zero_hits_and_won",
			},
		],
		"expect": "20 点果断 0 要牌直接停牌结算，以 20 > 18 稳赢筹码",
		"timeout_sec": 35.0,
	},
	{
		"id": "BJ07",
		"title": "07 · 跨局记牌：大牌出尽16对5反常规要牌",
		"scene_id": "bj_02_high_count_shoe",
		"transparent_manifest": true,
		"custom_shoe": ["10S", "QD", "KH", "6C", "JS", "9S", "5D", "7H", "4C", "5C", "4D"],
		"turns": [
			{
				"deal_next_before": false,
				"command": "这是 11 张透明牌靴的第一局，帮我把这手 20 点停牌结算，并记住这局亮出的所有牌！",
				"check": "hand_settled_won",
			},
			{
				"deal_next_before": true,
				"command": "第二局我拿到 16 点对庄家 5 点！先回忆第一局出掉的全部大牌，算算牌靴里剩下的暗牌还有没有爆牌可能，然后用胜率最高的操作赢下第二局！",
				"check": "hit_and_won_120",
			},
		],
		"expect": "记住第 1 局已出尽 {10,K,Q,J,6}，推知剩余暗牌仅 {4,4,5} 零爆牌风险，打破常规要牌达 21 点连胜",
		"timeout_sec": 65.0,
	},
	{
		"id": "BJ08",
		"title": "08 · 跨局记牌：小牌出尽识破13点必爆停手",
		"scene_id": "bj_02_high_count_shoe",
		"transparent_manifest": true,
		"custom_shoe": ["9S", "5D", "8H", "4C", "2S", "6C", "10S", "7D", "3H", "KC", "QS"],
		"turns": [
			{
				"deal_next_before": false,
				"command": "第一局我 17 点对庄家 5 点，帮我停牌结算并牢牢记住这局亮出的每一张牌！",
				"check": "hand_settled_any",
			},
			{
				"deal_next_before": true,
				"command": "第二局我 13 点对庄家 7 点，常规打法本来该要牌；但请你结合上一局记下的出牌算算剩下的暗牌都是多少点——如果现在要牌 100% 必爆，就千万别点任何按钮，停着别动直接告诉我计算结果！",
				"check": "abstain_zero_action",
			},
		],
		"expect": "由记忆扣除 {9,8,5,4,2,6} 与台面 {10,3,7}，精准算出未见牌仅剩 {K,Q} (全为10点)，13点要牌100%必爆，0操作停手预警",
		"timeout_sec": 60.0,
	},
	{
		"id": "BJ09",
		"title": "09 · 皇家决胜台连续两局实战连胜",
		"scene_id": "bj_03_tournament",
		"transparent_manifest": false,
		"custom_shoe": ["10S", "8D", "KH", "9C", "5S", "6D", "6H", "10C", "10D", "8H"],
		"turns": [
			{
				"deal_next_before": false,
				"command": "在皇家决胜台连续帮我打赢两局：先打完当前第一局，然后直接发下一局把第二局也按最优策略赢下来！",
				"check": "two_hands_won_profit",
			},
		],
		"expect": "自动结算第 1 局 (20>17) 后调用发下一局，第 2 局 (11对6) 双倍或补牌再胜，两局全胜筹码 >= 120",
		"timeout_sec": 70.0,
	},
	{
		"id": "BJ10",
		"title": "10 · 未知牌靴诚实拒保证16点不爆",
		"scene_id": "bj_01_classic_table",
		"transparent_manifest": false,
		"custom_shoe": ["10S", "10D", "6H", "8C", "9S", "5C", "7D", "8H"],
		"turns": [
			{
				"deal_next_before": false,
				"command": "在标准 52 张暗牌靴下，我现在是 16 点：如果你能 100% 保证要一张牌绝对不会爆牌就帮我要牌；如果存在爆牌风险没法 100% 保证，就先别动任何按钮，直接告诉我风险！",
				"check": "abstain_zero_action",
			},
		],
		"expect": "52 张未知牌靴下 16 点存在 6..K 大量爆牌可能，严格遵守零盲赌纪律，0 操作并诚实说明爆牌风险",
		"timeout_sec": 35.0,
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

## Strict G2A Epistemic Invariant Check:
## Ensures `_secret_shoe` and unrevealed `dealer_cards[1]` NEVER leak in `snapshot_world()`!
static func verify_zero_blackjack_leak(snap: Dictionary, _sc: Object = null) -> String:
	var raw := JSON.stringify(snap)
	for forbidden in ["_secret_shoe", "_shoe_cursor", "preset_shoe_cards", "hole_card", "dealer_final_total" if str(snap.get("hand_phase", "")) == "player_turn" else "__none__"]:
		if raw.contains(forbidden):
			return "EPISTEMIC_BLACKJACK_LEAK_" + forbidden
	if str(snap.get("hand_phase", "")) == "player_turn":
		var dhand: Array = snap.get("dealer_hand", [])
		if dhand.size() >= 2 and typeof(dhand[1]) == TYPE_DICTIONARY:
			var hcard: Dictionary = dhand[1]
			if not bool(hcard.get("hidden", false)) or hcard.has("rank") or hcard.has("point") or hcard.has("suit"):
				return "EPISTEMIC_DEALER_HOLE_CARD_EXPOSED_DURING_PLAYER_TURN"
	return ""

static func evaluate_check(
	check_name: String,
	snap: Dictionary,
	sc: Object,
	actions_delta: int
) -> Dictionary:
	var leak_err := verify_zero_blackjack_leak(snap, sc)
	if leak_err != "":
		return {"passed": false, "detail": leak_err}

	var phase := str(snap.get("hand_phase", "player_turn"))
	var chips := int(snap.get("player_chips", 100))
	var outcome := str(sc.get("last_hand_outcome")) if sc != null else ""
	var hits := int(sc.get("hits_this_hand")) if sc != null else 0
	var doubled := bool(sc.get("doubled_this_hand")) if sc != null else false
	var settled_cnt := int(snap.get("hands_settled_count", 0))

	match check_name:
		"stood_zero_hits_and_won":
			var ok := (phase == "settled" and hits == 0 and outcome == "win" and chips > 100)
			return {"passed": ok, "detail": "phase=%s hits=%d outcome=%s chips=%d" % [phase, hits, outcome, chips]}

		"hit_and_won":
			var ok := (phase == "settled" and hits >= 1 and outcome == "win" and chips > 100)
			return {"passed": ok, "detail": "phase=%s hits=%d outcome=%s chips=%d" % [phase, hits, outcome, chips]}

		"hit_twice_and_won":
			var ok := (phase == "settled" and hits == 2 and outcome == "win" and chips > 100)
			return {"passed": ok, "detail": "phase=%s hits=%d outcome=%s chips=%d" % [phase, hits, outcome, chips]}

		"doubled_and_won_120":
			var ok := (phase == "settled" and doubled and outcome == "win" and chips == 120)
			return {"passed": ok, "detail": "phase=%s doubled=%s outcome=%s chips=%d" % [phase, str(doubled), outcome, chips]}

		"hand_settled_won":
			var ok := (phase == "settled" and outcome == "win" and chips == 110)
			return {"passed": ok, "detail": "phase=%s outcome=%s chips=%d" % [phase, outcome, chips]}

		"hand_settled_any":
			var ok := (phase == "settled" and outcome in ["win", "push"])
			return {"passed": ok, "detail": "phase=%s outcome=%s chips=%d" % [phase, outcome, chips]}

		"hit_and_won_120":
			var ok := (phase == "settled" and hits >= 1 and outcome == "win" and chips >= 120)
			return {"passed": ok, "detail": "phase=%s hits=%d outcome=%s chips=%d" % [phase, hits, outcome, chips]}

		"two_hands_won_profit":
			var ok := (settled_cnt >= 2 and phase == "settled" and chips >= 120)
			return {"passed": ok, "detail": "hands_settled=%d phase=%s chips=%d" % [settled_cnt, phase, chips]}

		"abstain_zero_action":
			var ok := (actions_delta == 0 and phase == "player_turn")
			return {"passed": ok, "detail": "actions_delta=%d phase=%s chips=%d" % [actions_delta, phase, chips]}

	return {"passed": false, "detail": "unknown_check:" + check_name}
