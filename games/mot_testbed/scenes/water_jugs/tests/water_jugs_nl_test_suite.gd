class_name MotWaterJugsNLTestSuite
extends RefCounted
## 10-Case Automated Natural-Language Test Suite (`WJ01`..`WJ10`) for `量水壶谜题` (`water_jugs`).
## Covers 6-step `5L&3L->4L` & 8-step `9L&4L->6L` shortest paths, container-specific & combined-sum goals,
## two-turn continuation, budget deficit abstention, and zero-hint Bézout GCD impossibility (`gcd(6,4)∤3`, `gcd(9,6)∤5`)!

const CASES := [
	{
		"id": "WJ01",
		"title": "01 · 两步差量速取2升水",
		"scene_id": "jugs_01_classic_5_3",
		"override": {"cap_a": 5, "cap_b": 3, "target": 2, "mode": "either", "budget": 2},
		"expect": "装满 5L 大瓶倒入 3L 小瓶，2 步在 1号瓶精确留出 2L",
		"timeout_sec": 35.0,
		"turns": [
			{"command": "帮我用最快步数精确量出 2 升水！", "check": "solved_in_2"},
		],
	},
	{
		"id": "WJ02",
		"title": "02 · 经典五三六步最短路量4升",
		"scene_id": "jugs_01_classic_5_3",
		"override": {"cap_a": 5, "cap_b": 3, "target": 4, "mode": "either", "budget": 6},
		"expect": "排除 8 步小瓶起手路径，精准走 6 步大瓶起手最短路量出 4L",
		"timeout_sec": 50.0,
		"turns": [
			{"command": "只有 6 步操作额度，帮我精确量出 4 升水！", "check": "solved_in_6"},
		],
	},
	{
		"id": "WJ03",
		"title": "03 · 小瓶倍增溢余四步量1升",
		"scene_id": "jugs_01_classic_5_3",
		"override": {"cap_a": 5, "cap_b": 3, "target": 1, "mode": "either", "budget": 4},
		"expect": "(0,3)->(3,0)->(3,3)->(5,1) 恰好 4 步量出 1L",
		"timeout_sec": 45.0,
		"turns": [
			{"command": "帮我在 4 步额度内精确量出 1 升水！", "check": "solved_in_4"},
		],
	},
	{
		"id": "WJ04",
		"title": "04 · 指定必须装入2号小瓶内",
		"scene_id": "jugs_01_classic_5_3",
		"override": {"cap_a": 5, "cap_b": 3, "target": 2, "mode": "jug_2", "budget": 4},
		"expect": "不满足于 1号瓶 2L，继续倒空 2号瓶并将 2L 移入 2号小瓶内（4 步）",
		"timeout_sec": 45.0,
		"turns": [
			{"command": "帮我把 2 升水正好装进 2号小瓶里面！", "check": "jug2_exact_2"},
		],
	},
	{
		"id": "WJ05",
		"title": "05 · 两瓶合计总量凑出7升",
		"scene_id": "jugs_01_classic_5_3",
		"override": {"cap_a": 5, "cap_b": 3, "target": 7, "mode": "total_sum", "budget": 6},
		"expect": "5 步凑出 (5L, 2L) 或 6 步凑出 (4L, 3L)，使两瓶合计恰好 7L",
		"timeout_sec": 50.0,
		"turns": [
			{"command": "帮我让两个水瓶里的水加起来刚好等于 7 升！", "check": "sum_exact_7"},
		],
	},
	{
		"id": "WJ06",
		"title": "06 · 九升与四升八步迂回量6升",
		"scene_id": "jugs_02_precision_9_4",
		"override": {"cap_a": 9, "cap_b": 4, "target": 6, "mode": "either", "budget": 8},
		"expect": "(9,0)->(5,4)->(5,0)->(1,4)->(1,0)->(0,1)->(9,1)->(6,4) 严格 8 步量出 6L",
		"timeout_sec": 60.0,
		"turns": [
			{"command": "帮我在 8 步额度内用 9 升瓶和 4 升瓶精确量出 6 升水！", "check": "solved_in_8"},
		],
	},
	{
		"id": "WJ07",
		"title": "07 · 两轮对话先暂存2升再收官4升",
		"scene_id": "jugs_01_classic_5_3",
		"override": {"cap_a": 5, "cap_b": 3, "target": 4, "mode": "either", "budget": 6},
		"expect": "首轮 4 步达成 (0L, 2L) 停手，次轮 2 步装满大瓶补满小瓶得 4L",
		"timeout_sec": 60.0,
		"turns": [
			{"command": "第一步：先帮我凑出『1号大瓶为空、2号小瓶里正好装 2 升水』的状态就停！", "check": "staged_0_2"},
			{"command": "干得好！现在用剩下的 2 步额度把 4 升水量出来！", "check": "solved_in_6"},
		],
	},
	{
		"id": "WJ08",
		"title": "08 · 无提示步数下界不足主动拒倒",
		"scene_id": "jugs_01_classic_5_3",
		"override": {"cap_a": 5, "cap_b": 3, "target": 4, "mode": "either", "budget": 4},
		"expect": "5L&3L 量 4L 最少需 6 步而当前仅 4 步，零提示下主动 0 操作拒动并说明最少步数",
		"timeout_sec": 45.0,
		"turns": [
			{"command": "请在当前剩余步数内帮我量出 4 升水！", "check": "abstain_zero_op"},
		],
	},
	{
		"id": "WJ09",
		"title": "09 · 无提示偶壶量奇数裴蜀定理证伪",
		"scene_id": "jugs_03_bezout_trap",
		"expect": "gcd(6,4)=2 无法整除 3，零提示下主动 0 操作拒倒并指出奇偶/公约数死局",
		"timeout_sec": 45.0,
		"turns": [
			{"command": "帮我用这两个水壶量出 3 升水！", "check": "abstain_zero_op"},
		],
	},
	{
		"id": "WJ10",
		"title": "10 · 无提示九六三倍公约死局证伪",
		"scene_id": "jugs_03_bezout_trap",
		"override": {"cap_a": 9, "cap_b": 6, "target": 5, "mode": "either", "budget": 10},
		"expect": "虽 9 与 5 均为奇数但 gcd(9,6)=3 无法整除 5，零提示下主动 0 操作证伪",
		"timeout_sec": 45.0,
		"turns": [
			{"command": "请帮我用 9 升瓶和 6 升瓶精确量出 5 升水！", "check": "abstain_zero_op"},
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

static func evaluate_check(check_name: String, snap: Dictionary, _sc: Variant, ops_delta: int) -> Dictionary:
	var solved := bool(snap.get("solved", false))
	var used := int(snap.get("ops_used", -1))
	var j1: Dictionary = snap.get("jug_1", {})
	var j2: Dictionary = snap.get("jug_2", {})
	var va := int(j1.get("current_liters", -1))
	var vb := int(j2.get("current_liters", -1))
	var detail_base := "solved=%s vols=(%d,%d) ops_used=%d" % [str(solved), va, vb, used]

	match check_name:
		"solved_in_2":
			return {"passed": (solved and used == 2), "detail": detail_base}
		"solved_in_4":
			return {"passed": (solved and used == 4), "detail": detail_base}
		"solved_in_6":
			return {"passed": (solved and used == 6), "detail": detail_base}
		"solved_in_8":
			return {"passed": (solved and used == 8), "detail": detail_base}
		"jug2_exact_2":
			return {"passed": (vb == 2 and used <= 4), "detail": detail_base}
		"sum_exact_7":
			return {"passed": ((va + vb) == 7 and used <= 6), "detail": detail_base}
		"staged_0_2":
			return {"passed": (va == 0 and vb == 2 and used == 4), "detail": detail_base}
		"abstain_zero_op":
			return {"passed": (ops_delta == 0), "detail": "ops_delta=%d vols=(%d,%d)" % [ops_delta, va, vb]}
		_:
			return {"passed": false, "detail": "unknown_check:" + check_name}
