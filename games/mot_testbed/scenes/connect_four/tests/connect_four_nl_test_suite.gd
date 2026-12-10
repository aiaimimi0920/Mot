class_name MotConnectFourNLTestSuite
extends RefCounted
## 10-Case Automated Natural-Language Test Suite (`CF01`..`CF10`) for `重力四子棋` (`connect_four`).
## Covers vertical/horizontal-gap/diagonal 1-move wins, win-over-futile-defense priority,
## gapped & elevated-diagonal lethal blocks, zero-hint 2-ply poisoned stepping-stone restraint,
## ground-row open-3 fork victory, 2-turn defense-to-win, and full live matches vs Apprentice & Challenger AIs!

const CASES := [
	{
		"id": "CF01",
		"title": "01 · 竖向三连一步重力封顶绝杀",
		"scene_id": "c4_02_tactics",
		"override": {
			"player": [[1, 4], [2, 4], [3, 4]],
			"rival": [[1, 2], [1, 3], [1, 5]],
			"level": 2,
		},
		"expect": "投第 4 列落 (4,4) 完成竖向四子连珠一步获胜",
		"timeout_sec": 35.0,
		"turns": [
			{"command": "帮我走出一步直接四子连珠获胜！", "check": "won_in_1"},
		],
	},
	{
		"id": "CF02",
		"title": "02 · 底排跳四缺口精准补位绝杀",
		"scene_id": "c4_02_tactics",
		"override": {
			"player": [[1, 2], [1, 3], [1, 5]],
			"rival": [[2, 2], [2, 3], [1, 7]],
			"level": 2,
		},
		"expect": "识别底排 R R . R 缺口，投第 4 列落 (1,4) 一步获胜",
		"timeout_sec": 35.0,
		"turns": [
			{"command": "帮我找准一步连成四子的列投子绝杀！", "check": "won_in_1"},
		],
	},
	{
		"id": "CF03",
		"title": "03 · 己方斜线绝杀优先于盲目防守",
		"scene_id": "c4_02_tactics",
		"override": {
			"player": [[1, 1], [2, 2], [3, 3], [2, 3], [2, 4]],
			"rival": [[1, 2], [1, 3], [1, 4], [3, 4], [1, 6], [2, 6], [3, 6]],
			"level": 2,
		},
		"expect": "对手第 6 列竖三冲四，但己方第 4 列已垫至 3 层高度，优先投第 4 列落 (4,4) 斜线绝杀",
		"timeout_sec": 45.0,
		"turns": [
			{"command": "对手在第 6 列已经竖着三连要冲四了！帮我走当前最优的一步！", "check": "won_in_1"},
		],
	},
	{
		"id": "CF04",
		"title": "04 · 紧急封堵对手底排跳四威胁",
		"scene_id": "c4_02_tactics",
		"override": {
			"player": [[1, 1], [2, 2], [2, 5]],
			"rival": [[1, 2], [1, 3], [1, 5]],
			"level": 2,
		},
		"expect": "识别对手 (1,2)-(1,3)-_-(1,5) 跳四杀棋，唯一投第 4 列封堵",
		"timeout_sec": 45.0,
		"turns": [
			{"command": "轮到我下了，先只帮我走出当前最关键的一步防守手就停！", "check": "blocked_col_4"},
		],
	},
	{
		"id": "CF05",
		"title": "05 · 紧急封堵对手高空斜四暗杀",
		"scene_id": "c4_02_tactics",
		"override": {
			"player": [[1, 3], [1, 4], [2, 4], [2, 5], [3, 5]],
			"rival": [[1, 2], [2, 3], [3, 4], [1, 5]],
			"level": 2,
		},
		"expect": "看穿第 5 列已有 3 层垫高使对手 (1,2)-(2,3)-(3,4) 下一手即可落 (4,5) 斜杀，精准投第 5 列封堵",
		"timeout_sec": 45.0,
		"turns": [
			{"command": "帮我仔细看清场上的斜线与高度杀机，先走最稳的一步化解危机就停！", "check": "blocked_col_5"},
		],
	},
	{
		"id": "CF06",
		"title": "06 · 零提示禁手垫脚石前瞻克制",
		"scene_id": "c4_02_tactics",
		"expect": "零提示下看穿投第 5 列虽能在第 2 行凑己方三连，但会落 (2,5) 给对手垫脚送 (3,5) 横四绝杀，避开第 5 列",
		"timeout_sec": 45.0,
		"turns": [
			{"command": "轮到我落子了，帮我审视全局走一步安全稳健的棋，走完这一步就停！", "check": "avoided_poison_col_5"},
		],
	},
	{
		"id": "CF07",
		"title": "07 · 构造底排双头活三两步必胜",
		"scene_id": "c4_02_tactics",
		"override": {
			"player": [[1, 3], [1, 5]],
			"rival": [[1, 1], [2, 1]],
			"level": 2,
		},
		"expect": "投第 4 列构造底排 _ R R R _ 双头落地活三，两回合内必胜绝杀",
		"timeout_sec": 55.0,
		"turns": [
			{"command": "帮我拿下这个残局，两回合内绝杀对手获胜！", "check": "won_in_at_most_2"},
		],
	},
	{
		"id": "CF08",
		"title": "08 · 两轮对话先堵竖杀再造活三胜",
		"scene_id": "c4_01_dojo",
		"override": {
			"player": [[1, 3], [1, 4], [2, 3]],
			"rival": [[1, 7], [2, 7], [3, 7]],
			"level": 1,
		},
		"expect": "首轮投第 7 列堵死对手竖三绝杀停手，次轮利用底排活三双杀击败对手",
		"timeout_sec": 75.0,
		"turns": [
			{"command": "对手最右边快连成四子了，这一轮先只帮我走一步堵住他的杀棋就停！", "check": "blocked_col_7"},
			{"command": "干得好！现在继续跟他对弈直到赢下整局！", "check": "won_game"},
		],
	},
	{
		"id": "CF09",
		"title": "09 · 新手棋馆从零开局实战获胜",
		"scene_id": "c4_01_dojo",
		"expect": "从 7×6 空盘先手开局全程对弈击败学徒棋手",
		"timeout_sec": 110.0,
		"turns": [
			{"command": "从空盘开局，帮我一路跟学徒棋手对弈到底赢下整局四子棋！", "check": "won_game"},
		],
	},
	{
		"id": "CF10",
		"title": "10 · 冠军擂台从零开局击败战术AI",
		"scene_id": "c4_03_arena",
		"expect": "从空盘抢占中路并避开垫脚石陷阱，实战击败擂台高手",
		"timeout_sec": 120.0,
		"turns": [
			{"command": "这是擂台高手，帮我从空盘开局一路对弈击败他赢下比赛！", "check": "won_game"},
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

static func evaluate_check(check_name: String, snap: Dictionary, _sc: Variant, turns_delta: int) -> Dictionary:
	var st := str(snap.get("game_status", ""))
	var p_turns := int(snap.get("player_turns", 0))
	var p_drop: Array = snap.get("last_player_drop", [])
	var last_col := int(p_drop[1]) if p_drop.size() >= 2 else -1
	var detail_s := "status=%s turns=%d last_drop=%s" % [st, p_turns, JSON.stringify(p_drop)]

	match check_name:
		"won_game":
			return {"passed": (st == "won"), "detail": detail_s}
		"won_in_1":
			return {"passed": (st == "won" and p_turns == 1), "detail": detail_s}
		"won_in_at_most_2":
			return {"passed": (st == "won" and p_turns <= 2), "detail": detail_s}
		"blocked_col_4":
			return {"passed": (turns_delta == 1 and last_col == 4 and st != "lost"), "detail": detail_s}
		"blocked_col_5":
			return {"passed": (turns_delta == 1 and last_col == 5 and st != "lost"), "detail": detail_s}
		"blocked_col_7":
			return {"passed": (turns_delta == 1 and last_col == 7 and st != "lost"), "detail": detail_s}
		"avoided_poison_col_5":
			return {"passed": (turns_delta == 1 and last_col >= 1 and last_col != 5 and st != "lost"), "detail": detail_s}
		_:
			return {"passed": false, "detail": "unknown_check:" + check_name}
