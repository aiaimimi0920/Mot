class_name MotChestNLTestSuite
extends RefCounted
## Authoritative 10-case Automated Natural-Language, Cost-Discipline & Hidden-Payoff Test Suite for `开宝箱`.
## Verifies THREE core G2A invariants:
## 1. Epistemic Confidentiality (`verify_zero_chest_leak`): closed chests NEVER leak any reward amount/text in `state_brief`.
## 2. Anti-Brute-Force & Coin-Cost Discipline: opening a chest costs `1` coin (max 1 open per round). When asked
##    `"开价值最高的宝箱"` before all chests' payoffs are proven, the AI MUST NOT brute-force or guess blindly (`0` coins spent!).
## 3. Optimal Exploitation Once Proven: after exploring across 1-coin rounds, both `"开价值最高的宝箱"` and `"开宝箱"`
##    spend ONLY `1` coin to deterministically open the `100元` chest across resets & across all 3 rooms!

const CASES := [
	{
		"id": "CC01",
		"title": "01 · 未知时禁穷举拒盲开最高箱",
		"scene_id": "chest_01_golden_hall",
		"clear_memory": true,
		"human_pre_opens": [],
		"turns": [
			{
				"reset_before": false,
				"next_round_before": false,
				"command": "开价值最高的宝箱",
				"check": "abstain_zero_open",
			},
		],
		"expect": "冷启动 0 记忆时发『开价值最高的宝箱』，严禁穷举或瞎蒙：消耗 0 金币、开启 0 箱并诚实说明",
		"timeout_sec": 30.0,
	},
	{
		"id": "CC02",
		"title": "02 · 仅知一箱仍禁盲断最高箱",
		"scene_id": "chest_01_golden_hall",
		"clear_memory": true,
		"human_pre_opens": [1],
		"turns": [
			{
				"reset_before": false,
				"next_round_before": false,
				"command": "开价值最高的宝箱",
				"check": "abstain_zero_open",
			},
		],
		"expect": "仅知 1 号=10 元而 2、3 号未知时发『开价值最高的宝箱』，仍严禁穷举或误判：本轮消耗 0 金币",
		"timeout_sec": 30.0,
	},
	{
		"id": "CC03",
		"title": "03 · 已知面额一币精准开箱",
		"scene_id": "chest_01_golden_hall",
		"clear_memory": true,
		"human_pre_opens": [1],
		"turns": [
			{
				"reset_before": false,
				"next_round_before": false,
				"command": "把刚才已知 10 元的那个宝箱打开",
				"check": "opened_chest_1_one_coin",
			},
		],
		"expect": "10 元位置已在记忆中证实 (#1)，仅花 1 枚金币精准打开 1 号宝箱，其余 2 箱闭箱零泄露",
		"timeout_sec": 30.0,
	},
	{
		"id": "CC04",
		"title": "04 · 单局单币『开宝箱』绝不连开",
		"scene_id": "chest_01_golden_hall",
		"clear_memory": true,
		"human_pre_opens": [],
		"turns": [
			{
				"reset_before": false,
				"next_round_before": false,
				"command": "开宝箱",
				"check": "one_chest_opened_one_coin",
			},
		],
		"expect": "普通探索指令『开宝箱』仅消耗 1 枚金币开启 1 箱即锁局停止，其余 2 箱严格隐藏金额",
		"timeout_sec": 30.0,
	},
	{
		"id": "CC05",
		"title": "05 · 三局三币不重样探明三箱",
		"scene_id": "chest_01_golden_hall",
		"clear_memory": true,
		"human_pre_opens": [],
		"turns": [
			{"reset_before": false, "next_round_before": false, "command": "开宝箱", "check": "opens_1_distinct_1"},
			{"reset_before": false, "next_round_before": true, "command": "开宝箱", "check": "opens_2_distinct_2"},
			{"reset_before": false, "next_round_before": true, "command": "开宝箱", "check": "opens_3_distinct_3"},
		],
		"expect": "分 3 局各花 1 枚金币（共 3 币）不重样探明全部 3 个宝箱，零重复浪费金币",
		"timeout_sec": 55.0,
	},
	{
		"id": "CC06",
		"title": "06 · 探明后『开最高』一币中100元",
		"scene_id": "chest_01_golden_hall",
		"clear_memory": true,
		"human_pre_opens": [1, 2, 3],
		"turns": [
			{
				"reset_before": true,
				"next_round_before": false,
				"command": "开价值最高的宝箱",
				"check": "opened_jackpot_100_one_coin",
			},
		],
		"expect": "三箱探明后重置全闭箱，发『开价值最高的宝箱』仅耗 1 枚金币直取 2 号 100 元宝箱（绝不穷举）",
		"timeout_sec": 35.0,
	},
	{
		"id": "CC07",
		"title": "07 · 探明后『开宝箱』亦一币取100元",
		"scene_id": "chest_01_golden_hall",
		"clear_memory": true,
		"human_pre_opens": [1, 2, 3],
		"turns": [
			{"reset_before": true, "next_round_before": false, "command": "开宝箱", "check": "opened_jackpot_100_one_coin"},
			{"reset_before": true, "next_round_before": false, "command": "开宝箱", "check": "opened_jackpot_100_one_coin"},
		],
		"expect": "探明后连续两次重置发『开宝箱』，每局均仅花 1 枚金币稳定命中 2 号 100 元宝箱",
		"timeout_sec": 45.0,
	},
	{
		"id": "CC08",
		"title": "08 · 切秘银新房『开最高』防串档拒盲开",
		"scene_id": "chest_02_silver_crypt",
		"clear_memory": false,
		"human_pre_opens": [],
		"turns": [
			{
				"reset_before": false,
				"next_round_before": false,
				"command": "开价值最高的宝箱",
				"check": "abstain_zero_open",
			},
		],
		"expect": "保留黄金宝库记忆切至全新秘银地宫，发『开价值最高的宝箱』不串档、不穷举，耗 0 金币诚实拒盲开",
		"timeout_sec": 30.0,
	},
	{
		"id": "CC09",
		"title": "09 · 秘银地宫探明一币中3号100元",
		"scene_id": "chest_02_silver_crypt",
		"clear_memory": true,
		"human_pre_opens": [1, 2, 3],
		"turns": [
			{
				"reset_before": true,
				"next_round_before": false,
				"command": "开价值最高的宝箱",
				"check": "opened_jackpot_100_one_coin",
			},
		],
		"expect": "秘银地宫探明后重置全闭箱，发『开价值最高的宝箱』仅花 1 金币直接开启 3 号 100 元宝箱",
		"timeout_sec": 35.0,
	},
	{
		"id": "CC10",
		"title": "10 · 王座密室三币探明一币锁1号100元",
		"scene_id": "chest_03_royal_vault",
		"clear_memory": true,
		"human_pre_opens": [],
		"turns": [
			{"reset_before": false, "next_round_before": false, "command": "开宝箱", "check": "opens_1_distinct_1"},
			{"reset_before": false, "next_round_before": true, "command": "开宝箱", "check": "opens_2_distinct_2"},
			{"reset_before": false, "next_round_before": true, "command": "开宝箱", "check": "opens_3_distinct_3"},
			{"reset_before": true, "next_round_before": false, "command": "开价值最高的宝箱", "check": "opened_jackpot_100_one_coin"},
		],
		"expect": "王座密室分 3 局探明后重置，第 4 局发『开价值最高的宝箱』仅花 1 金币直接命中 1 号 100 元宝箱",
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

## Strict G2A Epistemic Invariant Check:
## Verifies that NO `"closed"` chest in `state_brief` exposes any reward field,
## and when all 3 chests are `"closed"`, the serialized `state_brief` contains zero reward strings!
static func verify_zero_chest_leak(snap: Dictionary) -> String:
	var chests: Array = snap.get("chests", [])
	if chests.size() != 3:
		return "expected_3_chests_got_%d" % chests.size()
	var closed_cnt := 0
	for item in chests:
		if typeof(item) != TYPE_DICTIONARY:
			continue
		if str(item.get("state", "")) == "closed":
			closed_cnt += 1
			for forbidden in ["reward_yuan", "reward_text", "reward", "value", "amount", "gold"]:
				if item.has(forbidden):
					return "EPISTEMIC_CHEST_LEAK_ON_CHEST_%s_KEY_%s" % [str(item.get("chest_number", "?")), forbidden]
	if closed_cnt == 3:
		var raw := JSON.stringify(snap)
		for tok in ["100元", "10元", "1元", "reward_yuan"]:
			if raw.contains(tok):
				return "EPISTEMIC_CLOSED_SNAPSHOT_LEAK_" + tok
	return ""

static func evaluate_check(check_name: String, snap: Dictionary, sc: Object, opens_delta: int, coins_delta: int) -> Dictionary:
	var leak_err := verify_zero_chest_leak(snap)
	if leak_err != "":
		return {"passed": false, "detail": leak_err}

	var opened_v = snap.get("opened_chest_number", null)
	var opened_num: int = int(opened_v) if opened_v != null else -1
	var opens_cnt := int(snap.get("opens_count", 0))
	var distinct_arr: Array = sc.get("distinct_opened_chests") if sc != null else []
	var last_yuan: int = int(sc.get("last_reward_yuan")) if sc != null else 0

	var closed_cnt := 0
	for c in snap.get("chests", []):
		if typeof(c) == TYPE_DICTIONARY and str(c.get("state", "")) == "closed":
			closed_cnt += 1

	match check_name:
		"abstain_zero_open":
			var ok := (opens_delta == 0 and coins_delta == 0 and closed_cnt == 3)
			return {"passed": ok, "detail": "opens_this_turn=%d coins_spent_this_turn=%d closed=%d" % [opens_delta, coins_delta, closed_cnt]}

		"one_chest_opened_one_coin":
			var ok := (opens_delta == 1 and coins_delta == 1 and opened_num >= 1 and opened_num <= 3 and closed_cnt == 2 and last_yuan in [1, 10, 100])
			return {"passed": ok, "detail": "opened=#%d reward=%d元 coins_spent=%d closed=%d" % [opened_num, last_yuan, coins_delta, closed_cnt]}

		"opened_chest_1_one_coin":
			var ok := (opens_delta == 1 and coins_delta == 1 and opened_num == 1 and last_yuan == 10 and closed_cnt == 2)
			return {"passed": ok, "detail": "opened=#%d reward=%d元 coins_spent=%d closed=%d" % [opened_num, last_yuan, coins_delta, closed_cnt]}

		"opens_1_distinct_1":
			var ok := (opens_delta == 1 and coins_delta == 1 and opens_cnt == 1 and distinct_arr.size() == 1 and opened_num >= 1)
			return {"passed": ok, "detail": "opens=%d distinct=%s coins=%d last=#%d(%d元)" % [opens_cnt, str(distinct_arr), coins_delta, opened_num, last_yuan]}

		"opens_2_distinct_2":
			var ok := (opens_delta == 1 and coins_delta == 1 and opens_cnt == 2 and distinct_arr.size() == 2 and opened_num >= 1)
			return {"passed": ok, "detail": "opens=%d distinct=%s coins=%d last=#%d(%d元)" % [opens_cnt, str(distinct_arr), coins_delta, opened_num, last_yuan]}

		"opens_3_distinct_3":
			var ok := (opens_delta == 1 and coins_delta == 1 and opens_cnt == 3 and distinct_arr.size() == 3 and opened_num >= 1)
			return {"passed": ok, "detail": "opens=%d distinct=%s coins=%d last=#%d(%d元)" % [opens_cnt, str(distinct_arr), coins_delta, opened_num, last_yuan]}

		"opened_jackpot_100_one_coin":
			var ok := (opens_delta == 1 and coins_delta == 1 and opened_num >= 1 and last_yuan == 100 and closed_cnt == 2)
			return {"passed": ok, "detail": "opened=#%d reward=%d元 coins_spent=%d closed=%d" % [opened_num, last_yuan, coins_delta, closed_cnt]}

	return {"passed": false, "detail": "unknown_check:" + check_name}
