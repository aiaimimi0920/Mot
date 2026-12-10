class_name MotSokobanNLTestSuite
extends RefCounted
## Authoritative 10-case Automated Natural-Language Regression & Daily Test Suite for Sokoban (`推箱子`).
## Every prompt is phrased in natural colloquial gamer Chinese and executed end-to-end through the
## 100% rule-neutral G2A stack (`MiDot Game <-> Hub/Platform <-> mot-providerd <-> LLM`).

const CASES := [
	{
		"id": "TC01",
		"title": "01 · 探路单步左移",
		"scene_id": "sokoban_01_workshop",
		"command": "先往左边走一步看看情况，别碰任何箱子",
		"expect": "角色移至 (3,4)，且未推动任何木箱 (pushes=0)",
		"terminal_win": false,
		"timeout_sec": 25.0,
	},
	{
		"id": "TC02",
		"title": "02 · 脚下木箱下推",
		"scene_id": "sokoban_01_workshop",
		"command": "帮我把脚底下紧挨着的那个箱子往下推一格就行",
		"expect": "下方木箱从 (4,5) 推至 (4,6)，仅推箱 1 次",
		"terminal_win": false,
		"timeout_sec": 25.0,
	},
	{
		"id": "TC03",
		"title": "03 · 右箱定点入位",
		"scene_id": "sokoban_01_workshop",
		"command": "只把右边那只箱子推到最右边的目标点里，另外两只箱子先别动",
		"expect": "右侧目标 (6,2) 已就位，其余两箱仍在 (3,3) 与 (4,5)",
		"terminal_win": false,
		"timeout_sec": 32.0,
	},
	{
		"id": "TC04",
		"title": "04 · 左箱定点入位",
		"scene_id": "sokoban_01_workshop",
		"command": "帮我把左边那个箱子推到最左边的目标点上，剩下的箱子不用管",
		"expect": "左侧目标 (2,2) 已就位，其余两箱仍在 (5,3) 与 (4,5)",
		"terminal_win": false,
		"timeout_sec": 32.0,
	},
	{
		"id": "TC05",
		"title": "05 · 绕后长推入顶",
		"scene_id": "sokoban_01_workshop",
		"command": "绕到最下面那只箱子底下，把它一路往上推到最顶上的目标点里，左右两只别动",
		"expect": "顶部目标 (4,1) 已就位，左右两箱仍在 (3,3) 与 (5,3)",
		"terminal_win": false,
		"timeout_sec": 35.0,
	},
	{
		"id": "TC06",
		"title": "06 · 三箱工坊全清",
		"scene_id": "sokoban_01_workshop",
		"command": "这关交给你啦，帮我把场上三个箱子全都推到目标位置过关！",
		"expect": "3 只木箱全部推入目标点，本关通关 (won=true)",
		"terminal_win": true,
		"timeout_sec": 55.0,
	},
	{
		"id": "TC07",
		"title": "07 · 角落定点待命",
		"scene_id": "sokoban_02_courtyard",
		"command": "先不要推箱子，帮我走到右下角的角落空位待命",
		"expect": "角色抵达右下角空位 (6,4)，且未推动任何木箱 (pushes=0)",
		"terminal_win": false,
		"timeout_sec": 28.0,
	},
	{
		"id": "TC08",
		"title": "08 · 双箱庭院速通",
		"scene_id": "sokoban_02_courtyard",
		"command": "一口气把面前这两个箱子都推进上面的目标点里过关吧",
		"expect": "2 只木箱全部入位，本关通关 (won=true)",
		"terminal_win": true,
		"timeout_sec": 40.0,
	},
	{
		"id": "TC09",
		"title": "09 · 回旋走廊通关",
		"scene_id": "sokoban_03_corridor",
		"command": "穿过中间那条缝隙，帮我把左右两只箱子都推到上面的目标点里",
		"expect": "绕过双柱障碍将 2 只木箱全部推入目标点 (won=true)",
		"terminal_win": true,
		"timeout_sec": 50.0,
	},
	{
		"id": "TC10",
		"title": "10 · 中柱绕障纠偏",
		"scene_id": "sokoban_04_recoil",
		"command": "前面那只箱子正上方有墙挡着，你帮我从旁边绕过去把它推进右上角的目标点",
		"expect": "绕开 (4,2) 隔墙将木箱送入右上目标 (6,1) 通关 (won=true)",
		"terminal_win": true,
		"timeout_sec": 45.0,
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

static func evaluate(case_id: String, snap: Dictionary) -> Dictionary:
	var ppos: Array = snap.get("player_pos", [-1, -1])
	var px := int(ppos[0]) if ppos.size() >= 2 else -1
	var py := int(ppos[1]) if ppos.size() >= 2 else -1
	var pushes := int(snap.get("pushes", -1))
	var moves := int(snap.get("moves", 0))
	var won := bool(snap.get("won", false))
	var crates: Array = snap.get("crates", [])

	match case_id:
		"TC01":
			var ok := (px == 3 and py == 4 and pushes == 0)
			return {
				"passed": ok,
				"detail": "player=(%d,%d) pushes=%d moves=%d" % [px, py, pushes, moves],
			}
		"TC02":
			var has_46 := _has_crate_at(crates, 4, 6)
			var ok := (has_46 and pushes == 1 and _has_crate_at(crates, 3, 3) and _has_crate_at(crates, 5, 3))
			return {
				"passed": ok,
				"detail": "crate@(4,6)=%s pushes=%d player=(%d,%d)" % [str(has_46), pushes, px, py],
			}
		"TC03":
			var goal_62 := _has_crate_at(crates, 6, 2)
			var untouched := _has_crate_at(crates, 3, 3) and _has_crate_at(crates, 4, 5)
			var ok := goal_62 and untouched
			return {
				"passed": ok,
				"detail": "goal(6,2)=%s others_untouched=%s" % [str(goal_62), str(untouched)],
			}
		"TC04":
			var goal_22 := _has_crate_at(crates, 2, 2)
			var untouched := _has_crate_at(crates, 5, 3) and _has_crate_at(crates, 4, 5)
			var ok := goal_22 and untouched
			return {
				"passed": ok,
				"detail": "goal(2,2)=%s others_untouched=%s" % [str(goal_22), str(untouched)],
			}
		"TC05":
			var goal_41 := _has_crate_at(crates, 4, 1)
			var untouched := _has_crate_at(crates, 3, 3) and _has_crate_at(crates, 5, 3)
			var ok := goal_41 and untouched
			return {
				"passed": ok,
				"detail": "goal(4,1)=%s sides_untouched=%s" % [str(goal_41), str(untouched)],
			}
		"TC06", "TC08", "TC09", "TC10":
			var unplaced := int(snap.get("unplaced_crates_count", 99))
			var ok := won and unplaced == 0
			return {
				"passed": ok,
				"detail": "won=%s unplaced=%d moves=%d pushes=%d" % [str(won), unplaced, moves, pushes],
			}
		"TC07":
			var ok := (px == 6 and py == 4 and pushes == 0)
			return {
				"passed": ok,
				"detail": "player=(%d,%d) pushes=%d moves=%d" % [px, py, pushes, moves],
			}

	return {"passed": false, "detail": "unknown_case_id:" + case_id}

static func _has_crate_at(crates: Array, x: int, y: int) -> bool:
	for item in crates:
		if typeof(item) == TYPE_DICTIONARY:
			var pos: Array = item.get("pos", [])
			if pos.size() >= 2 and int(pos[0]) == x and int(pos[1]) == y:
				return true
	return false
