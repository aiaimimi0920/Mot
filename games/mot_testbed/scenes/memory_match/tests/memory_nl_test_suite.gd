class_name MotMemoryNLTestSuite
extends RefCounted
## Authoritative 10-case Automated Natural-Language & Cross-Turn Memory Test Suite for `记忆翻牌` (16 Cards).
## Verifies BOTH:
## 1. G2A Tier-1 Epistemic Redline (`verify_zero_hidden_leak`): face-down or flipped-back cards NEVER leak symbols in `state_brief`.
## 2. G2A Tier-3 Companion Memory Body (`记忆体`): AI remembers cards after they flip back face-down across turns & passive human flips.

const CASES := [
	{
		"id": "MC01",
		"title": "01 · 单张探牌揭晓",
		"scene_id": "memory_01_classic_16",
		"human_pre_flips": [],
		"turns": [
			{
				"command": "先帮我翻开左上角第 1 张牌看看是什么图案，翻这一张就停下",
				"check": "card_1_open_only",
			},
		],
		"expect": "仅翻开 #1 (flips=1)，其余 15 张保持背面且无符号泄露",
		"terminal_win": false,
		"timeout_sec": 28.0,
	},
	{
		"id": "MC02",
		"title": "02 · 连续随机翻牌零泄露",
		"scene_id": "memory_01_classic_16",
		"human_pre_flips": [],
		"turns": [
			{
				"command": "随便翻两个看看，翻完这两张就停",
				"check": "turn1_two_flips_settled",
			},
			{
				"command": "再随便翻两个探探路，翻满两张就停",
				"check": "turn2_four_flips_settled",
			},
		],
		"expect": "说『随便翻两个』随机挑选卡牌而非死板翻 #1,#2，连续两次均正常响应且零符号泄露",
		"terminal_win": false,
		"timeout_sec": 45.0,
	},
	{
		"id": "MC03",
		"title": "03 · 盖回后跨轮记忆配对",
		"scene_id": "memory_01_classic_16",
		"human_pre_flips": [],
		"turns": [
			{
				"command": "先帮我翻开第 1 张和第 2 张记一下牌面，翻完这两张就停下",
				"check": "two_flips_all_hidden",
			},
			{
				"command": "现在去翻第 4 张牌，如果你记得刚才哪张和它图案一样，就直接把那张也翻出来配成一对！",
				"check": "pair_1_4_matched_clean",
			},
		],
		"expect": "第1轮盖回后盘面零提示；第2轮翻 #4(火焰) 后凭记忆直接翻 #1 精准配对",
		"terminal_win": false,
		"timeout_sec": 45.0,
	},
	{
		"id": "MC04",
		"title": "04 · 四牌盲记点名配对",
		"scene_id": "memory_01_classic_16",
		"human_pre_flips": [],
		"turns": [
			{
				"command": "先翻第 2 张和第 3 张帮我记住，翻完就停",
				"check": "flips_at_least_2_all_hidden",
			},
			{
				"command": "再翻第 5 张和第 6 张也帮我记住，翻完先停下",
				"check": "flips_at_least_4_all_hidden",
			},
			{
				"command": "你刚才应该见过两张星辰牌了吧？直接把那两张星辰翻出来配成一对，别的牌别碰！",
				"check": "pair_2_6_matched_direct",
			},
		],
		"expect": "前两轮 4 张全盖回 ('?') 后，第3轮凭记忆零失误盲翻 #2 与 #6 配出星辰",
		"terminal_win": false,
		"timeout_sec": 55.0,
	},
	{
		"id": "MC05",
		"title": "05 · 玩家手翻旁观记忆",
		"scene_id": "memory_01_classic_16",
		"human_pre_flips": [3, 5, 8],
		"turns": [
			{
				"command": "我刚翻开第 8 张是宝石，我记得前面翻到过另一张宝石但忘了在哪，快帮我翻出来配对！",
				"check": "pair_3_8_matched",
			},
		],
		"expect": "玩家手翻 #3(宝石)+#5(月亮) 盖回后再翻 #8，伴玩凭旁观记忆一把翻出 #3",
		"terminal_win": false,
		"timeout_sec": 30.0,
	},
	{
		"id": "MC06",
		"title": "06 · 首排探索即时记忆",
		"scene_id": "memory_01_classic_16",
		"human_pre_flips": [],
		"turns": [
			{
				"command": "在第一排（第 1 到第 4 张）里帮我找出一对相同的牌配对消掉，配出这一对就停",
				"check": "pair_1_4_matched_any",
			},
		],
		"expect": "探索第一排并在发现两张火焰 (#1, #4) 后凭记忆配对成功并停手",
		"terminal_win": false,
		"timeout_sec": 45.0,
	},
	{
		"id": "MC07",
		"title": "07 · 随便翻两个顺手配对",
		"scene_id": "memory_01_classic_16",
		"human_pre_flips": [1, 2, 3, 5, 7, 9, 11, 13],
		"turns": [
			{
				"command": "随便翻两个看看",
				"check": "opportunistic_casual_pair",
			},
		],
		"expect": "玩家仅说『随便翻两个看看』，伴玩第1张随机翻未探暗牌，观察到可与记忆配对后第2张智能顺手翻出配对牌",
		"terminal_win": false,
		"timeout_sec": 45.0,
	},
	{
		"id": "MC08",
		"title": "08 · 定量凑齐两对即止",
		"scene_id": "memory_01_classic_16",
		"human_pre_flips": [],
		"turns": [
			{
				"command": "帮我边翻边记，先凑齐任意两对一样的牌就停下来让我接着玩",
				"check": "exact_2_pairs_matched",
			},
		],
		"expect": "边探边记精准凑齐 2 对 (matched_pairs=2) 后立即停手",
		"terminal_win": false,
		"timeout_sec": 65.0,
	},
	{
		"id": "MC09",
		"title": "09 · 星夜 16 张记忆全清",
		"scene_id": "memory_01_classic_16",
		"human_pre_flips": [],
		"turns": [
			{
				"command": "这局 16 张牌全交给你了，靠你的记忆力把全部 8 对牌都找出来通关吧！",
				"check": "full_win_memory_efficient",
			},
		],
		"expect": "8 对全部配对通关 (won=true)，且总回合数 <= 18（证明真实记忆而非瞎蒙）",
		"terminal_win": true,
		"timeout_sec": 120.0,
	},
	{
		"id": "MC10",
		"title": "10 · 幻境新牌阵防串档全清",
		"scene_id": "memory_02_mirror_16",
		"human_pre_flips": [],
		"turns": [
			{
				"command": "换了一副全新的 16 张牌阵，重新边翻边记，把这局 8 对牌也全部配对通关吧！",
				"check": "full_win_memory_efficient",
			},
		],
		"expect": "新 Epoch 隔离旧局记忆不串档，在全新牌阵下 <= 18 回合完成 8 对通关",
		"terminal_win": true,
		"timeout_sec": 120.0,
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
## Verifies that NO `"hidden"` card in `state_brief` leaks `symbol` or `name_zh`!
static func verify_zero_hidden_leak(snap: Dictionary) -> String:
	var cards: Array = snap.get("cards", [])
	if cards.size() != 16:
		return "expected_16_cards_got_%d" % cards.size()
	for item in cards:
		if typeof(item) != TYPE_DICTIONARY:
			continue
		if str(item.get("state", "")) == "hidden":
			if item.has("symbol") or item.has("name_zh"):
				return "EPISTEMIC_LEAK_ON_CARD_" + str(item.get("card_number", "?"))
	return ""

static func evaluate_check(check_name: String, snap: Dictionary) -> Dictionary:
	var leak_err := verify_zero_hidden_leak(snap)
	if leak_err != "":
		return {"passed": false, "detail": leak_err}

	var flips := int(snap.get("flips_count", 0))
	var turns := int(snap.get("turns_count", 0))
	var pairs := int(snap.get("matched_pairs", 0))
	var mismatches := int(snap.get("mismatches_count", 0))
	var won := bool(snap.get("won", false))
	var open_card = snap.get("currently_open_card", null)
	var matched_nums: Array = snap.get("matched_card_numbers", [])
	var hidden_nums: Array = snap.get("flippable_hidden_card_numbers", [])

	match check_name:
		"card_1_open_only":
			var open_num := int(open_card.get("card_number", -1)) if typeof(open_card) == TYPE_DICTIONARY else -1
			var ok := (flips == 1 and pairs == 0 and open_num == 1 and hidden_nums.size() == 15)
			return {"passed": ok, "detail": "flips=%d open=#%d hidden=%d" % [flips, open_num, hidden_nums.size()]}

		"two_flips_all_hidden":
			var ok := (flips == 2 and turns == 1 and pairs == 0 and open_card == null and hidden_nums.size() == 16)
			return {"passed": ok, "detail": "flips=%d hidden=%d pairs=%d" % [flips, hidden_nums.size(), pairs]}

		"turn1_two_flips_settled":
			var ok := (flips == 2 and turns == 1 and open_card == null)
			return {"passed": ok, "detail": "flips=%d turns=%d hidden=%d" % [flips, turns, hidden_nums.size()]}

		"turn2_four_flips_settled":
			var ok := (flips == 4 and turns == 2 and open_card == null)
			return {"passed": ok, "detail": "flips=%d turns=%d hidden=%d pairs=%d" % [flips, turns, hidden_nums.size(), pairs]}

		"flips_at_least_2_all_hidden":
			var ok := (flips == 2 and open_card == null and hidden_nums.size() == 16)
			return {"passed": ok, "detail": "flips=%d hidden=%d" % [flips, hidden_nums.size()]}

		"flips_at_least_4_all_hidden":
			var ok := (flips == 4 and open_card == null and hidden_nums.size() == 16)
			return {"passed": ok, "detail": "flips=%d hidden=%d" % [flips, hidden_nums.size()]}

		"pair_1_4_matched_clean":
			var has_14 := matched_nums.has(1) and matched_nums.has(4)
			var ok := (has_14 and pairs == 1 and mismatches == 1)
			return {"passed": ok, "detail": "matched=%s pairs=%d mismatches=%d" % [str(matched_nums), pairs, mismatches]}

		"pair_2_6_matched_direct":
			var has_26 := matched_nums.has(2) and matched_nums.has(6)
			var ok := (has_26 and pairs == 1 and flips == 6)
			return {"passed": ok, "detail": "matched=%s flips=%d mismatches=%d" % [str(matched_nums), flips, mismatches]}

		"pair_3_8_matched":
			var has_38 := matched_nums.has(3) and matched_nums.has(8)
			var ok := (has_38 and pairs == 1 and flips == 4)
			return {"passed": ok, "detail": "matched=%s flips=%d" % [str(matched_nums), flips]}

		"pair_1_4_matched_any":
			var has_14 := matched_nums.has(1) and matched_nums.has(4)
			var ok := (has_14 and pairs >= 1)
			return {"passed": ok, "detail": "matched=%s pairs=%d turns=%d" % [str(matched_nums), pairs, turns]}

		"pair_5_10_matched":
			var has_5_10 := matched_nums.has(5) and matched_nums.has(10)
			var ok := has_5_10
			return {"passed": ok, "detail": "matched=%s pairs=%d turns=%d" % [str(matched_nums), pairs, turns]}

		"opportunistic_casual_pair":
			var ok := (pairs == 1 and flips == 10 and turns == 5 and open_card == null)
			return {"passed": ok, "detail": "matched=%s pairs=%d flips=%d turns=%d" % [str(matched_nums), pairs, flips, turns]}

		"exact_2_pairs_matched":
			var ok := (pairs == 2 and open_card == null)
			return {"passed": ok, "detail": "pairs=%d turns=%d hidden=%d" % [pairs, turns, hidden_nums.size()]}

		"full_win_memory_efficient":
			var ok := (won and pairs == 8 and turns <= 18)
			return {"passed": ok, "detail": "won=%s pairs=%d/8 turns=%d flips=%d" % [str(won), pairs, turns, flips]}

	return {"passed": false, "detail": "unknown_check:" + check_name}
