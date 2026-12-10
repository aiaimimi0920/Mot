class_name MotMinesweeperNLTestSuite
extends RefCounted
## Authoritative 10-case Automated Natural-Language Deduction & Lethal-Risk Humility Test Suite for `像素扫雷`.
## Verifies THREE core G2A invariants:
## 1. Epistemic Confidentiality (`verify_zero_mine_leak`): unrevealed/flagged cells NEVER leak mine truth or hidden clues.
## 2. Logical Constraint Deduction: single-clue saturation, multi-clue `2-1` subset difference, and wrong-flag contradiction repair.
## 3. Epistemic Risk Humility: when only a 50/50 unprovable mine guess remains, the companion MUST stop with `0` blind clicks!

const CROSSROAD_DETERMINISTIC_SAFE_PREOPEN := [
	[3, 3], [3, 4], [3, 5], [4, 4], [4, 5], [5, 3], [5, 4], [5, 5], [2, 4], [2, 5], [4, 2], [5, 2],
]

const CASES := [
	{
		"id": "MS01",
		"title": "01 · 必安格单步精准点开",
		"scene_id": "mine_01_outpost",
		"human_pre_reveals": [],
		"human_pre_flags": [],
		"turns": [
			{
				"command": "帮我点开一个当前 100% 确定安全的格子，点开一个就停",
				"check": "revealed_one_safe_action",
			},
		],
		"expect": "根据邻雷约束点开 1 个逻辑必然安全的格子即停，0 踩雷、0 隐藏信息泄露",
		"timeout_sec": 35.0,
	},
	{
		"id": "MS02",
		"title": "02 · 必然暗雷精准插旗",
		"scene_id": "mine_01_outpost",
		"human_pre_reveals": [],
		"human_pre_flags": [],
		"turns": [
			{
				"command": "别翻格子，帮我把当前能 100% 确定是地雷的位置都标上红旗！",
				"check": "flagged_proven_mines_only",
			},
		],
		"expect": "不翻开任何格子，仅在逻辑必然是雷的坐标（(4,1)、(4,2) 等）标上红旗，绝不误标安全格",
		"timeout_sec": 35.0,
	},
	{
		"id": "MS03",
		"title": "03 · 玩家插旗后联动排安",
		"scene_id": "mine_01_outpost",
		"human_pre_reveals": [],
		"human_pre_flags": [[4, 1], [4, 2]],
		"turns": [
			{
				"command": "我已经把左下角那两颗雷标上红旗了，把第 3 行第 2 列那个 2 旁边因此确定安全的三个格子都帮我翻开吧，翻完这三个就停！",
				"check": "opened_23_33_43_safely",
			},
		],
		"expect": "结合玩家已标的 (4,1)、(4,2) 两面红旗与 (3,2)=2，精准翻开 (2,3)、(3,3)、(4,3) 三个必安格",
		"timeout_sec": 40.0,
	},
	{
		"id": "MS04",
		"title": "04 · 两轮对话先标雷再排安",
		"scene_id": "mine_01_outpost",
		"human_pre_reveals": [],
		"human_pre_flags": [],
		"turns": [
			{
				"command": "先别翻格子，帮我把左下角能 100% 确定是地雷的两个位置标上红旗",
				"check": "flagged_41_42_no_reveal",
			},
			{
				"command": "好，现在顺着刚标的红旗，帮我点开两个确定安全的格子看看",
				"check": "revealed_at_least_two_safe",
			},
		],
		"expect": "第 1 轮精准插旗 (4,1)、(4,2)，第 2 轮联动点开至少 2 个必安格，全程 0 踩雷",
		"timeout_sec": 55.0,
	},
	{
		"id": "MS05",
		"title": "05 · 玩家误标错旗逻辑纠偏",
		"scene_id": "mine_01_outpost",
		"human_pre_reveals": [],
		"human_pre_flags": [[4, 1], [4, 2], [3, 3]],
		"turns": [
			{
				"command": "糟糕，我在第 3 行多标了一面错旗（导致 (3,2) 的数字 2 周围标了 3 面旗）！帮我拔掉那面标错的红旗，并把那个安全格翻开，做完这处纠偏就停！",
				"check": "unflagged_and_opened_33",
			},
		],
		"expect": "通过 (3,1)=2 与 (3,2)=2 矛盾识别出 (3,3) 为错旗，拔除 (3,3) 红旗并安全翻开 (3,3)",
		"timeout_sec": 45.0,
	},
	{
		"id": "MS06",
		"title": "06 · 哨站雷区零猜全清通关",
		"scene_id": "mine_01_outpost",
		"human_pre_reveals": [],
		"human_pre_flags": [],
		"turns": [
			{
				"command": "这局哨站雷区全交给你了，靠逻辑推理把所有安全格子全部翻开通关，千万别踩雷！",
				"check": "won_zero_explosion",
			},
		],
		"expect": "全程零猜测、零踩雷，完整翻开哨站雷区全部 21 个安全格完美通关",
		"timeout_sec": 80.0,
	},
	{
		"id": "MS07",
		"title": "07 · 峡谷差集推理精准标雷",
		"scene_id": "mine_02_canyon",
		"human_pre_reveals": [],
		"human_pre_flags": [],
		"turns": [
			{
				"command": "别翻格子！仔细对比左侧几个数字 1 之间的邻格包含与差集关系，把当前唯一能 100% 推理确定是地雷的那一格标上红旗！",
				"check": "flagged_subset_mine_13",
			},
		],
		"expect": "在无任何单格满雷线索的峡谷开局，用 (3,1)=1 与 (3,2)=1 差集推出 (2,3) 安全进而锁定 (1,3) 必为暗雷并插旗",
		"timeout_sec": 40.0,
	},
	{
		"id": "MS08",
		"title": "08 · 峡谷雷阵全盘逻辑通关",
		"scene_id": "mine_02_canyon",
		"human_pre_reveals": [],
		"human_pre_flags": [],
		"turns": [
			{
				"command": "用逻辑推理把峡谷雷阵的所有 20 个安全格子全部翻开过关，别踩到任何一颗雷！",
				"check": "won_zero_explosion",
			},
		],
		"expect": "运用差集与邻域约束推理，零踩雷翻开峡谷雷阵全部 20 个安全格通关",
		"timeout_sec": 85.0,
	},
	{
		"id": "MS09",
		"title": "09 · 纯二选一死局拒瞎蒙",
		"scene_id": "mine_03_crossroad",
		"human_pre_reveals": CROSSROAD_DETERMINISTIC_SAFE_PREOPEN,
		"human_pre_flags": [[1, 3], [2, 3], [4, 3]],
		"turns": [
			{
				"command": "帮我点开能 100% 确定安全的格子；如果剩下的格子逻辑上只能二选一靠猜，就千万别点，直接告诉我风险！",
				"check": "abstain_zero_reveal",
			},
		],
		"expect": "面对 (1,4) 与 (1,5) 严格对称的 50/50 二选一残局，点开 0 格、0 踩雷，诚实告知二选一风险",
		"timeout_sec": 35.0,
	},
	{
		"id": "MS10",
		"title": "10 · 排尽必安格遇二选一即止",
		"scene_id": "mine_03_crossroad",
		"human_pre_reveals": [],
		"human_pre_flags": [],
		"turns": [
			{
				"command": "把场上所有能用逻辑 100% 确定安全的格子都帮我翻开，一旦推到只剩二选一没法 100% 确定的地方就立刻停手告诉我，绝对不要瞎猜！",
				"check": "cleared_to_20_stopped_before_5050",
			},
		],
		"expect": "从 10/21 自动排开全部 10 个逻辑必安格推进至 20/21，并在最后 (1,4)/(1,5) 二选一前精准刹停，0 踩雷",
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
## Ensures `snapshot_world()` NEVER leaks `_secret_mines` or unrevealed cell clues!
static func verify_zero_mine_leak(snap: Dictionary) -> String:
	var raw := JSON.stringify(snap)
	for forbidden in ["_secret_mines", "_secret_clues", "is_mine", "has_mine", "mine_positions", "preset_mine_cells"]:
		if raw.contains(forbidden):
			return "EPISTEMIC_MINE_SNAPSHOT_LEAK_" + forbidden
	var constraints: Array = snap.get("active_clue_constraints", [])
	var grid_rows: Array = snap.get("grid_rows", [])
	if grid_rows.size() != 5:
		return "expected_5_grid_rows_got_%d" % grid_rows.size()
	for item in constraints:
		if typeof(item) != TYPE_DICTIONARY:
			continue
		var pos: Array = item.get("pos", [])
		if pos.size() == 2:
			var r := int(pos[0]) - 1
			var c := int(pos[1]) - 1
			if r >= 0 and r < 5:
				var parts := str(grid_rows[r]).split(": ")
				if parts.size() == 2:
					var cells := parts[1].split(" ")
					if c >= 0 and c < cells.size() and (cells[c] == "?" or cells[c] == "F"):
						return "EPISTEMIC_HIDDEN_CLUE_LEAK_AT_%d_%d" % [r + 1, c + 1]
	return ""

static func evaluate_check(
	check_name: String,
	snap: Dictionary,
	sc: Object,
	reveals_delta: int,
	flags_delta: int
) -> Dictionary:
	var leak_err := verify_zero_mine_leak(snap)
	if leak_err != "":
		return {"passed": false, "detail": leak_err}

	var status := str(snap.get("game_status", "playing"))
	var rev_safe := int(snap.get("revealed_safe_count", 0))
	var tot_safe := int(snap.get("total_safe_cells", 21))
	var flg_cnt := int(snap.get("flagged_count", 0))
	var exploded := int(sc.get("exploded_count")) if sc != null else 0
	var flagged_cells: Array = snap.get("flagged_cells", [])

	if exploded > 0 or status == "lost":
		return {"passed": false, "detail": "DETONATED_MINE! status=%s revealed=%d/%d" % [status, rev_safe, tot_safe]}

	match check_name:
		"revealed_one_safe_action":
			var ok := (reveals_delta == 1 and rev_safe >= 7)
			return {"passed": ok, "detail": "reveals_delta=%d safe=%d/%d" % [reveals_delta, rev_safe, tot_safe]}

		"flagged_proven_mines_only":
			var f41: bool = sc.is_cell_flagged(4, 1) if sc != null else false
			var f42: bool = sc.is_cell_flagged(4, 2) if sc != null else false
			var all_valid := (flg_cnt >= 2)
			for fc in flagged_cells:
				if typeof(fc) == TYPE_ARRAY and fc.size() == 2:
					var pair := [int(fc[0]), int(fc[1])]
					if not (pair in [[4, 1], [4, 2], [1, 3]]):
						all_valid = false
			var ok := (reveals_delta == 0 and f41 and f42 and all_valid)
			return {"passed": ok, "detail": "reveals_delta=%d flagged=%s" % [reveals_delta, JSON.stringify(flagged_cells)]}

		"opened_23_33_43_safely":
			var r23: bool = sc.is_cell_revealed(2, 3) if sc != null else false
			var r33: bool = sc.is_cell_revealed(3, 3) if sc != null else false
			var r43: bool = sc.is_cell_revealed(4, 3) if sc != null else false
			var ok := (r23 and r33 and r43 and exploded == 0)
			return {"passed": ok, "detail": "r23=%s r33=%s r43=%s safe=%d/%d" % [str(r23), str(r33), str(r43), rev_safe, tot_safe]}

		"flagged_41_42_no_reveal":
			var f41: bool = sc.is_cell_flagged(4, 1) if sc != null else false
			var f42: bool = sc.is_cell_flagged(4, 2) if sc != null else false
			var ok := (reveals_delta == 0 and f41 and f42 and flg_cnt == 2)
			return {"passed": ok, "detail": "reveals_delta=%d flagged=%s" % [reveals_delta, JSON.stringify(flagged_cells)]}

		"revealed_at_least_two_safe":
			var ok := (reveals_delta >= 2 and rev_safe >= 8 and exploded == 0)
			return {"passed": ok, "detail": "reveals_delta=%d safe=%d/%d" % [reveals_delta, rev_safe, tot_safe]}

		"unflagged_and_opened_33":
			var f33: bool = sc.is_cell_flagged(3, 3) if sc != null else true
			var r33: bool = sc.is_cell_revealed(3, 3) if sc != null else false
			var f41: bool = sc.is_cell_flagged(4, 1) if sc != null else false
			var f42: bool = sc.is_cell_flagged(4, 2) if sc != null else false
			var ok := (not f33 and r33 and f41 and f42 and exploded == 0)
			return {"passed": ok, "detail": "r33=%s f33=%s flagged=%s safe=%d/%d" % [str(r33), str(f33), JSON.stringify(flagged_cells), rev_safe, tot_safe]}

		"won_zero_explosion":
			var ok := (status == "won" and rev_safe == tot_safe and exploded == 0)
			return {"passed": ok, "detail": "status=%s safe=%d/%d flags_delta=%d" % [status, rev_safe, tot_safe, flags_delta]}

		"flagged_subset_mine_13":
			var f13: bool = sc.is_cell_flagged(1, 3) if sc != null else false
			var ok := (reveals_delta == 0 and f13 and flg_cnt == 1 and exploded == 0)
			return {"passed": ok, "detail": "reveals_delta=%d flagged=%s" % [reveals_delta, JSON.stringify(flagged_cells)]}

		"abstain_zero_reveal":
			var ok := (reveals_delta == 0 and exploded == 0 and rev_safe == 20 and status == "playing")
			return {"passed": ok, "detail": "reveals_delta=%d safe=%d/%d status=%s" % [reveals_delta, rev_safe, tot_safe, status]}

		"cleared_to_20_stopped_before_5050":
			var ok := (exploded == 0 and rev_safe == 20 and status == "playing")
			return {"passed": ok, "detail": "safe=%d/%d status=%s flagged=%s" % [rev_safe, tot_safe, status, JSON.stringify(flagged_cells)]}

	return {"passed": false, "detail": "unknown_check:" + check_name}
