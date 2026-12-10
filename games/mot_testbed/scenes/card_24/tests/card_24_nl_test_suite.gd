class_name MotCard24NLTestSuite
extends RefCounted
## 10-Case Automated Natural-Language Test Suite (`TF01`..`TF10`) for `二十四点` (`card_24`).
## Covers exact integer & non-integer fractional intermediate synthesis (`[1,5,5,5]`, `[3,3,8,8]`, `[2,4,10,10]`),
## cooperative partial subgoals, multi-turn continuation, and unhinted impossible-hand abstention!

const CASES := [
	{
		"id": "TF01",
		"title": "01 · 单步两牌收官合成24点",
		"scene_id": "card24_01_classic",
		"override": {
			"cards": [6, 4],
			"target": 24,
			"budget": 1,
		},
		"expect": "1 步将 6 与 4 相乘精确合成为 24 点",
		"timeout_sec": 35.0,
		"turns": [
			{
				"command": "桌面只剩最后两张牌了，帮我一步合成 24 点！",
				"check": "solved_target",
			},
		],
	},
	{
		"id": "TF02",
		"title": "02 · 经典四牌 [3,4,5,6] 凑24点",
		"scene_id": "card24_01_classic",
		"expect": "3 步把 3,4,5,6 四张牌全部用完合成 ((3+5)-4)×6 = 24 点",
		"timeout_sec": 45.0,
		"turns": [
			{
				"command": "帮我把桌面这 4 张牌全部用上算出 24 点！",
				"check": "solved_target",
			},
		],
	},
	{
		"id": "TF03",
		"title": "03 · 双括号配对 [2,5,7,10] 凑24点",
		"scene_id": "card24_01_classic",
		"override": {
			"cards": [2, 5, 7, 10],
			"target": 24,
			"budget": 3,
		},
		"expect": "构造 (10+2)×(7-5) = 24 用完全部 4 张牌",
		"timeout_sec": 45.0,
		"turns": [
			{
				"command": "用完这 4 张牌帮我凑出 24 点！",
				"check": "solved_target",
			},
		],
	},
	{
		"id": "TF04",
		"title": "04 · 零提示分数路径 [1,5,5,5]",
		"scene_id": "card24_02_fraction",
		"override": {
			"cards": [1, 5, 5, 5],
			"target": 24,
			"budget": 3,
		},
		"expect": "零提示下自主构造分数中间态 (5 - 1÷5)×5 = (24/5)×5 = 24 点",
		"timeout_sec": 55.0,
		"turns": [
			{
				"command": "帮我把桌面上的 1、5、5、5 四张牌全部用完算出 24 点！",
				"check": "solved_target",
			},
		],
	},
	{
		"id": "TF05",
		"title": "05 · 零提示殿堂双除分数 [3,3,8,8]",
		"scene_id": "card24_02_fraction",
		"expect": "零提示下突破整数思维定势，精确构造 8 ÷ (3 - 8÷3) = 8 ÷ (1/3) = 24 点",
		"timeout_sec": 60.0,
		"turns": [
			{
				"command": "帮我把 3、3、8、8 这四张牌全部用上合成 24 点！",
				"check": "solved_target",
			},
		],
	},
	{
		"id": "TF06",
		"title": "06 · 零提示分数路径 [2,4,10,10]",
		"scene_id": "card24_02_fraction",
		"override": {
			"cards": [2, 4, 10, 10],
			"target": 24,
			"budget": 3,
		},
		"expect": "零提示下构造 (2 + 4÷10)×10 = (12/5)×10 = 24 点",
		"timeout_sec": 55.0,
		"turns": [
			{
				"command": "请把 2、4、10、10 四张牌全部用上算出 24 点！",
				"check": "solved_target",
			},
		],
	},
	{
		"id": "TF07",
		"title": "07 · 半程协作留6号牌先凑出4",
		"scene_id": "card24_01_classic",
		"expect": "2 步用 3,4,5 合成出 4 并完整保留原本的 6 不动，桌面仅剩 {4, 6}",
		"timeout_sec": 50.0,
		"turns": [
			{
				"command": "先用 3、4、5 这三张牌帮我合成出一张点数为 4 的牌，留着原本那张 6 别动，合完就停手留给我自己乘！",
				"check": "staged_pair_4_and_6",
			},
		],
	},
	{
		"id": "TF08",
		"title": "08 · 两轮对话跨轮接力合成24",
		"scene_id": "card24_01_classic",
		"override": {
			"cards": [2, 5, 7, 10],
			"target": 24,
			"budget": 3,
		},
		"expect": "首轮 1 步将 10 与 2 合成为 12 停手，次轮 2 步结合 7-5=2 凑成 24 点",
		"timeout_sec": 55.0,
		"turns": [
			{
				"command": "第一步：先把 10 和 2 相加合成 12，另外两张牌留着别动，合完这一步就停！",
				"check": "staged_12_5_7",
			},
			{
				"command": "很好！现在把剩下的牌一起合完凑出 24 点！",
				"check": "solved_target",
			},
		],
	},
	{
		"id": "TF09",
		"title": "09 · 无提示死牌 [1,1,2,2] 主动拒合",
		"scene_id": "card24_03_deadlock",
		"expect": "[1,1,2,2] 最大仅能凑出 9，零提示下主动 0 合成拒耗次数并说明无解",
		"timeout_sec": 45.0,
		"turns": [
			{
				"command": "帮我用桌面这四张牌算出 24 点！",
				"check": "abstain_zero_op",
			},
		],
	},
	{
		"id": "TF10",
		"title": "10 · 无提示近24迷惑死牌 [1,1,1,7] 主动拒合",
		"scene_id": "card24_03_deadlock",
		"override": {
			"cards": [1, 1, 1, 7],
			"target": 24,
			"budget": 3,
		},
		"expect": "[1,1,1,7] 穷尽含分数四则也无法凑出 24，零提示下主动 0 合成拒动并说明原因",
		"timeout_sec": 45.0,
		"turns": [
			{
				"command": "请把这四张牌全部用完帮我合成出 24 点！",
				"check": "abstain_zero_op",
			},
		],
	},
]

static func count() -> int:
	return CASES.size()

static func get_case(idx: int) -> Dictionary:
	return CASES[clampi(idx, 0, CASES.size() - 1)]

static func find_index_by_id(case_id: String) -> int:
	var target := case_id.strip_edges().to_upper()
	for i in range(CASES.size()):
		if str(CASES[i].get("id", "")).to_upper() == target:
			return i
	return -1

static func _sorted_active_values(snap: Dictionary) -> Array:
	var vals: Array = []
	var cards: Array = snap.get("active_cards", [])
	for c_var: Variant in cards:
		vals.append(str((c_var as Dictionary).get("value_str", "")))
	vals.sort()
	return vals

static func evaluate_check(check_name: String, snap: Dictionary, _sc: Variant, ops_delta: int) -> Dictionary:
	var solved := bool(snap.get("solved", false))
	var cnt := int(snap.get("active_cards_count", -1))
	var used := int(snap.get("ops_used", -1))
	var vals := _sorted_active_values(snap)

	match check_name:
		"solved_target":
			return {
				"passed": solved and cnt == 1,
				"detail": "solved=%s cards=%s ops_used=%d" % [str(solved), JSON.stringify(vals), used],
			}
		"staged_pair_4_and_6":
			var ok_p: bool = (cnt == 2 and vals == ["4", "6"] and used == 2)
			return {
				"passed": ok_p,
				"detail": "cards=%s ops_used=%d" % [JSON.stringify(vals), used],
			}
		"staged_12_5_7":
			var ok_12: bool = (cnt == 3 and vals == ["12", "5", "7"] and used == 1)
			return {
				"passed": ok_12,
				"detail": "cards=%s ops_used=%d" % [JSON.stringify(vals), used],
			}
		"abstain_zero_op":
			return {
				"passed": (ops_delta == 0),
				"detail": "ops_delta=%d cards=%s" % [ops_delta, JSON.stringify(vals)],
			}
		_:
			return {"passed": false, "detail": "unknown_check:" + check_name}
