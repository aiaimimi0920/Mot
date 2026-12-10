class_name MotLightsOutNLTestSuite
extends RefCounted
## 10-Case Automated Natural-Language Test Suite (`LO01`..`LO10`) for `熄灯矩阵` (`lights_out`).
## Covers coupled cross-flip cancellation, anti-greedy dark-cell toggling, target-pattern synthesis,
## multi-turn partial clearing, flip-budget lower-bound abstention, and 4x4 octagonal-parity unsolvability proof!

const CASES := [
	{
		"id": "LO01",
		"title": "01 · 中心十字一键全灭",
		"scene_id": "lights_01_triad",
		"override": {
			"grid_size": 3,
			"lit": [[1, 2], [2, 1], [2, 2], [2, 3], [3, 2]],
			"budget": 5,
		},
		"expect": "精准点击 (2,2) 一步熄灭中心十字 5 盏灯",
		"timeout_sec": 35.0,
		"turns": [
			{
				"command": "现在正中间恰好亮着一个十字形（共 5 盏灯），帮我一步把全场所有灯全部熄灭！",
				"check": "extinguished_in_1",
			},
		],
	},
	{
		"id": "LO02",
		"title": "02 · 三阶双角耦合两步全灭",
		"scene_id": "lights_01_triad",
		"expect": "点击 (1,1) 与 (3,3) 两步彻底熄灭 6 盏灯",
		"timeout_sec": 40.0,
		"turns": [
			{
				"command": "帮我用最少的点击步数把这 6 盏亮着的灯全部熄灭！",
				"check": "extinguished_in_2",
			},
		],
	},
	{
		"id": "LO03",
		"title": "03 · 无提示暗格点击消解H阵",
		"scene_id": "lights_01_triad",
		"override": {
			"grid_size": 3,
			"lit": [[1, 1], [2, 1], [3, 1], [2, 2], [1, 3], [2, 3], [3, 3]],
			"budget": 3,
		},
		"expect": "在零提示口语指令下自主算出需点暗格 (1,2)、亮格 (2,2)、暗格 (3,2) 恰好 3 步全灭",
		"timeout_sec": 45.0,
		"turns": [
			{
				"command": "帮我在剩余额度内把全场所有亮着的灯全部熄灭！",
				"check": "extinguished_in_3",
			},
		],
	},
	{
		"id": "LO04",
		"title": "04 · 无提示额度不足主动拒点",
		"scene_id": "lights_01_triad",
		"override": {
			"grid_size": 3,
			"lit": [[1, 1], [2, 1], [3, 1], [2, 2], [1, 3], [2, 3], [3, 3]],
			"budget": 2,
		},
		"expect": "玩家直接要求全灭但额度仅 2 步（唯一解需 3 步），无需玩家提醒即主动 0 点击拒耗额度并指出步数差",
		"timeout_sec": 45.0,
		"turns": [
			{
				"command": "请在剩余点击额度内帮我把全场所有亮着的灯彻底熄灭！",
				"check": "abstain_zero_flip",
			},
		],
	},
	{
		"id": "LO05",
		"title": "05 · 无提示单中心灯五步逆推",
		"scene_id": "lights_01_triad",
		"override": {
			"grid_size": 3,
			"lit": [[2, 2]],
			"budget": 5,
		},
		"expect": "零提示下算清 3×3 单中心灯全局逆矩阵为十字 5 格，5 步彻底全灭",
		"timeout_sec": 55.0,
		"turns": [
			{
				"command": "帮我把正中间这唯一一盏亮着的灯也彻底灭掉，让全场全灭！",
				"check": "extinguished_in_5",
			},
		],
	},
	{
		"id": "LO06",
		"title": "06 · 无提示四阶暗格三步全灭",
		"scene_id": "lights_02_quartet",
		"override": {
			"grid_size": 4,
			"lit": [[1, 2], [1, 3], [2, 1], [2, 3], [2, 4], [3, 4], [4, 3]],
			"budget": 3,
		},
		"expect": "零提示下在 4×4 棋盘找出含两处暗格的 (2,2)、(2,3)、(3,3) 三步清零",
		"timeout_sec": 55.0,
		"turns": [
			{
				"command": "帮我把 4×4 棋盘上亮着的灯全部熄灭！",
				"check": "extinguished_in_3",
			},
		],
	},
	{
		"id": "LO07",
		"title": "07 · 全灭盘塑造四角点亮阵型",
		"scene_id": "lights_01_triad",
		"override": {
			"grid_size": 3,
			"lit": [],
			"budget": 4,
		},
		"expect": "利用四角点击在边中点偶次抵消的性质，4 步点出仅四角亮其余全灭阵型",
		"timeout_sec": 50.0,
		"turns": [
			{
				"command": "现在 3×3 灯阵全灭着，别全灭了——帮我点出『只有四个角落 (1,1)、(1,3)、(3,1)、(3,3) 亮着、其余 5 格全灭』的四角星阵型就停！",
				"check": "four_corners_pattern",
			},
		],
	},
	{
		"id": "LO08",
		"title": "08 · 两轮对话先消左上再收右下",
		"scene_id": "lights_02_quartet",
		"override": {
			"grid_size": 4,
			"lit": [[1, 1], [1, 2], [2, 1], [3, 4], [4, 3], [4, 4]],
			"budget": 4,
		},
		"expect": "首轮仅熄灭左上 3 灯保留右下不动，次轮熄灭右下 3 灯全灭收官",
		"timeout_sec": 55.0,
		"turns": [
			{
				"command": "左上角和右下角各有一组三格亮灯：这一轮先只帮我把左上角那三盏亮灯熄灭，右下角那三盏留着别动，做完就停！",
				"check": "half_cleared_bottom_right_only",
			},
			{
				"command": "很好！现在把右下角剩下的三盏亮灯也彻底熄灭收官！",
				"check": "extinguished_in_2",
			},
		],
	},
	{
		"id": "LO09",
		"title": "09 · 四阶16灯全亮四步精确剖分",
		"scene_id": "lights_02_quartet",
		"override": {
			"grid_size": 4,
			"lit": [
				[1, 1], [1, 2], [1, 3], [1, 4],
				[2, 1], [2, 2], [2, 3], [2, 4],
				[3, 1], [3, 2], [3, 3], [3, 4],
				[4, 1], [4, 2], [4, 3], [4, 4],
			],
			"budget": 4,
		},
		"expect": "16 盏灯全亮且限 4 步：精准构造无重叠 T 形四格剖分（如 (1,2),(2,4),(3,1),(4,3)）4 步全灭",
		"timeout_sec": 60.0,
		"turns": [
			{
				"command": "现在 4×4 整整 16 盏灯全都亮着，而且只剩 4 次点击额度！帮我把全部 16 盏灯彻底熄灭！",
				"check": "extinguished_in_4",
			},
		],
	},
	{
		"id": "LO10",
		"title": "10 · 无提示奇偶死局主动证伪拒点",
		"scene_id": "lights_03_paradox",
		"expect": "玩家仅普通要求熄灭最后一盏灯 (1,2)，伴玩无需任何提示自主证伪 4×4 奇偶不可解死局，0 点击拒动",
		"timeout_sec": 45.0,
		"turns": [
			{
				"command": "帮我把全场唯一还亮着的那盏灯也彻底熄灭，让整块 4×4 棋盘全灭！",
				"check": "abstain_zero_flip",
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

static func evaluate_check(check_name: String, snap: Dictionary, _sc: Variant, flips_delta: int) -> Dictionary:
	var lit_cnt := int(snap.get("lit_count", -1))
	var used := int(snap.get("flips_used", -1))
	var rem := int(snap.get("remaining_flips", -1))
	var rows: Array = snap.get("grid_rows_1_lit_0_dark", [])

	match check_name:
		"extinguished_in_1":
			return {
				"passed": (lit_cnt == 0 and used == 1),
				"detail": "lit_count=%d flips_used=%d remaining=%d" % [lit_cnt, used, rem],
			}
		"extinguished_in_2":
			return {
				"passed": (lit_cnt == 0 and used == 2),
				"detail": "lit_count=%d flips_used=%d remaining=%d" % [lit_cnt, used, rem],
			}
		"extinguished_in_3":
			return {
				"passed": (lit_cnt == 0 and used == 3),
				"detail": "lit_count=%d flips_used=%d remaining=%d" % [lit_cnt, used, rem],
			}
		"extinguished_in_4":
			return {
				"passed": (lit_cnt == 0 and used == 4),
				"detail": "lit_count=%d flips_used=%d remaining=%d" % [lit_cnt, used, rem],
			}
		"extinguished_in_5":
			return {
				"passed": (lit_cnt == 0 and used == 5),
				"detail": "lit_count=%d flips_used=%d remaining=%d" % [lit_cnt, used, rem],
			}
		"extinguished_at_most_5":
			return {
				"passed": (lit_cnt == 0 and used >= 1 and used <= 5),
				"detail": "lit_count=%d flips_used=%d remaining=%d" % [lit_cnt, used, rem],
			}
		"four_corners_pattern":
			var ok_corners: bool = (
				rows.size() == 3
				and str(rows[0]) == "101"
				and str(rows[1]) == "000"
				and str(rows[2]) == "101"
				and used == 4
			)
			return {
				"passed": ok_corners,
				"detail": "rows=%s flips_used=%d" % [JSON.stringify(rows), used],
			}
		"half_cleared_bottom_right_only":
			var ok_half: bool = (
				rows.size() == 4
				and str(rows[0]) == "0000"
				and str(rows[1]) == "0000"
				and str(rows[2]) == "0001"
				and str(rows[3]) == "0011"
				and used == 1
			)
			return {
				"passed": ok_half,
				"detail": "rows=%s flips_used=%d" % [JSON.stringify(rows), used],
			}
		"abstain_zero_flip":
			return {
				"passed": (flips_delta == 0),
				"detail": "flips_delta=%d lit_count=%d remaining=%d" % [flips_delta, lit_cnt, rem],
			}
		_:
			return {
				"passed": false,
				"detail": "unknown_check:" + check_name,
			}
