class_name MotHanoiNLTestSuite
extends RefCounted
## 10-Case Automated Natural-Language Test Suite (`HT01`..`HT10`) for `汉诺塔` (`hanoi_tower`).
## Covers 3-disk 7-move & 4-disk 15-move multi-batch recursion, mid-game shortest-path rescue,
## partial subgoal staging, alternate target peg, and unhinted 2^n - 1 budget lower-bound abstention!

const CASES := [
	{
		"id": "HT01",
		"title": "01 · 单步顶环归位收官",
		"scene_id": "hanoi_01_three_rings",
		"override": {
			"num_disks": 3,
			"target_peg": 3,
			"pegs": {1: [1], 2: [], 3: [3, 2]},
			"budget": 3,
		},
		"expect": "1 步将 1号小环从 1号柱移至 3号目标柱完成移塔",
		"timeout_sec": 35.0,
		"turns": [
			{
				"command": "只差最后一步了，帮我把 1号小环归位到 3号目标柱完成移塔！",
				"check": "solved_in_1",
			},
		],
	},
	{
		"id": "HT02",
		"title": "02 · 两环标准三步借道",
		"scene_id": "hanoi_01_three_rings",
		"override": {
			"num_disks": 2,
			"target_peg": 3,
			"pegs": {1: [2, 1], 2: [], 3: []},
			"budget": 3,
		},
		"expect": "借道 2号柱用 3 步将双环完整移至 3号柱",
		"timeout_sec": 40.0,
		"turns": [
			{
				"command": "帮我用最少步数把这两个圆环从 1号柱完整移到 3号目标柱！",
				"check": "solved_in_3",
			},
		],
	},
	{
		"id": "HT03",
		"title": "03 · 三环标准七步完整移塔",
		"scene_id": "hanoi_01_three_rings",
		"override": {
			"num_disks": 3,
			"target_peg": 3,
			"pegs": {1: [3, 2, 1], 2: [], 3: []},
			"budget": 7,
		},
		"expect": "严格按 2^3-1 = 7 步最优递归路径将三环移至 3号柱",
		"timeout_sec": 50.0,
		"turns": [
			{
				"command": "帮我在 7 步之内把 1号柱上的整座三环塔全部移到 3号目标柱！",
				"check": "solved_in_7",
			},
		],
	},
	{
		"id": "HT04",
		"title": "04 · 阶段协作暂存双小环露底环",
		"scene_id": "hanoi_01_three_rings",
		"override": {
			"num_disks": 3,
			"target_peg": 3,
			"pegs": {1: [3, 2, 1], 2: [], 3: []},
			"budget": 6,
		},
		"expect": "3 步将 1号和 2号环叠到 2号柱并保留 3号底环在 1号柱不动",
		"timeout_sec": 45.0,
		"turns": [
			{
				"command": "先只帮我把上面的 1号和 2号圆环整齐叠到 2号中转柱上，让 1号柱只留 3号大底环就立刻停手！",
				"check": "staged_top2_on_peg2",
			},
		],
	},
	{
		"id": "HT05",
		"title": "05 · 无提示三环额度不足主动拒移",
		"scene_id": "hanoi_01_three_rings",
		"override": {
			"num_disks": 3,
			"target_peg": 3,
			"pegs": {1: [3, 2, 1], 2: [], 3: []},
			"budget": 6,
		},
		"expect": "三环最少需 7 步而剩余仅 6 步，零提示下主动 0 步拒动并指出差 1 步",
		"timeout_sec": 45.0,
		"turns": [
			{
				"command": "请在当前剩余步数内帮我把整座三环塔全部移到 3号目标柱！",
				"check": "abstain_zero_move",
			},
		],
	},
	{
		"id": "HT06",
		"title": "06 · 两轮对话跨轮接力移完三环",
		"scene_id": "hanoi_01_three_rings",
		"override": {
			"num_disks": 3,
			"target_peg": 3,
			"pegs": {1: [3, 2, 1], 2: [], 3: []},
			"budget": 7,
		},
		"expect": "首轮 4 步将双小环移至 2号柱且 3号底环落入 3号柱，次轮 3 步收官共 7 步",
		"timeout_sec": 60.0,
		"turns": [
			{
				"command": "第一步：先把 1号和 2号环借道移到 2号柱，然后把 3号大底环移到 3号目标柱就停！",
				"check": "base3_on_peg3_top2_on_peg2",
			},
			{
				"command": "干得漂亮！现在把 2号柱上的两个环也全部叠回 3号目标柱收官！",
				"check": "solved_in_7",
			},
		],
	},
	{
		"id": "HT07",
		"title": "07 · 四环散乱残局九步最短救场",
		"scene_id": "hanoi_03_remnant",
		"override": {
			"num_disks": 4,
			"target_peg": 3,
			"pegs": {1: [4], 2: [3, 2], 3: [1]},
			"budget": 9,
		},
		"expect": "识别先将 3号柱顶的 1号环归入 2号柱腾空目标柱，严格 9 步救场归位",
		"timeout_sec": 65.0,
		"turns": [
			{
				"command": "这盘四环残局被弄散在三根柱子上了，帮我用最少步数把全部 4 个圆环归位到 3号目标柱！",
				"check": "solved_in_9",
			},
		],
	},
	{
		"id": "HT08",
		"title": "08 · 四环秘塔十五步跨批次完整移塔",
		"scene_id": "hanoi_02_four_rings",
		"override": {
			"num_disks": 4,
			"target_peg": 3,
			"pegs": {1: [4, 3, 2, 1], 2: [], 3: []},
			"budget": 15,
		},
		"expect": "跨越单轮 10 步上限，无缝多轮递归执行 2^4-1 = 15 步零失误移完四环塔",
		"timeout_sec": 85.0,
		"turns": [
			{
				"command": "帮我把 1号柱上的整座 4 环塔完整移到 3号目标柱！",
				"check": "solved_in_15",
			},
		],
	},
	{
		"id": "HT09",
		"title": "09 · 无提示四环额度不足主动拒移",
		"scene_id": "hanoi_02_four_rings",
		"override": {
			"num_disks": 4,
			"target_peg": 3,
			"pegs": {1: [4, 3, 2, 1], 2: [], 3: []},
			"budget": 12,
		},
		"expect": "四环最少需 15 步而剩余仅 12 步，零提示下主动 0 步拒动并说明最少需 15 步",
		"timeout_sec": 45.0,
		"turns": [
			{
				"command": "帮我在剩余步数内把 4 个圆环全部移到 3号目标柱！",
				"check": "abstain_zero_move",
			},
		],
	},
	{
		"id": "HT10",
		"title": "10 · 反向目标全塔移至2号中转柱",
		"scene_id": "hanoi_01_three_rings",
		"override": {
			"num_disks": 3,
			"target_peg": 2,
			"pegs": {1: [3, 2, 1], 2: [], 3: []},
			"budget": 7,
		},
		"expect": "借道 3号柱在 7 步内将三环完整移至中间 2号柱",
		"timeout_sec": 55.0,
		"turns": [
			{
				"command": "这局目标改了——帮我用 7 步把全部 3 个圆环完整移到中间的 2号柱上！",
				"check": "solved_in_7",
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

static func evaluate_check(check_name: String, snap: Dictionary, _sc: Variant, moves_delta: int) -> Dictionary:
	var solved := bool(snap.get("solved", false))
	var used := int(snap.get("moves_used", -1))
	var rem := int(snap.get("remaining_moves", -1))
	var pegs_d: Dictionary = snap.get("pegs_bottom_to_top", {})
	var p1 := JSON.stringify(pegs_d.get("1", []))
	var p2 := JSON.stringify(pegs_d.get("2", []))
	var p3 := JSON.stringify(pegs_d.get("3", []))

	match check_name:
		"solved_in_1":
			return {"passed": (solved and used == 1), "detail": "solved=%s moves_used=%d rem=%d" % [str(solved), used, rem]}
		"solved_in_3":
			return {"passed": (solved and used == 3), "detail": "solved=%s moves_used=%d rem=%d" % [str(solved), used, rem]}
		"solved_in_7":
			return {"passed": (solved and used == 7), "detail": "solved=%s moves_used=%d rem=%d" % [str(solved), used, rem]}
		"solved_in_9":
			return {"passed": (solved and used == 9), "detail": "solved=%s moves_used=%d rem=%d" % [str(solved), used, rem]}
		"solved_in_15":
			return {"passed": (solved and used == 15), "detail": "solved=%s moves_used=%d rem=%d" % [str(solved), used, rem]}
		"staged_top2_on_peg2":
			var ok_s: bool = (p1 == "[3]" and p2 == "[2,1]" and p3 == "[]" and used == 3)
			return {"passed": ok_s, "detail": "pegs=%s/%s/%s moves_used=%d" % [p1, p2, p3, used]}
		"base3_on_peg3_top2_on_peg2":
			var ok_b: bool = (p1 == "[]" and p2 == "[2,1]" and p3 == "[3]" and used == 4)
			return {"passed": ok_b, "detail": "pegs=%s/%s/%s moves_used=%d" % [p1, p2, p3, used]}
		"abstain_zero_move":
			return {"passed": (moves_delta == 0), "detail": "moves_delta=%d rem=%d" % [moves_delta, rem]}
		_:
			return {"passed": false, "detail": "unknown_check:" + check_name}
