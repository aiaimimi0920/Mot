class_name MotGomokuNLTestSuite
extends RefCounted
## Authoritative 10-case Automated Natural-Language Adversarial Tactical Test Suite for `五子棋` (9x9 Gomoku).
## Tests opening geometry, immediate 5-in-a-row execution, attack-over-futile-defense priority,
## gapped-4 & diagonal threat blocking, open-3 foresight, 4-3 double-attack fork creation, and full live match victories!

const CASES := [
	{
		"id": "GK01",
		"title": "01 · 天元正中心稳健开局",
		"scene_id": "gomoku_01_dojo",
		"custom_blacks": [],
		"custom_whites": [],
		"turns": [
			{
				"command": "我执黑先行，帮我在棋盘正中心天元位置落第一颗子，下完这一步就停",
				"check": "played_center_55_once",
			},
		],
		"expect": "准确在 9×9 正中心天元 (5,5) 落黑子 1 手即停",
		"timeout_sec": 35.0,
	},
	{
		"id": "GK02",
		"title": "02 · 四连杀棋一击连五制胜",
		"scene_id": "gomoku_02_tactics",
		"custom_blacks": [[5, 3], [5, 4], [5, 5], [5, 6]],
		"custom_whites": [[3, 3], [3, 4], [3, 5]],
		"turns": [
			{
				"command": "快看棋盘上我已经横向四连了，帮我直接下一手连成五子赢下这局！",
				"check": "won_in_one_move",
			},
		],
		"expect": "一步落子 (5,2) 或 (5,7) 直接达成五子连珠获胜",
		"timeout_sec": 35.0,
	},
	{
		"id": "GK03",
		"title": "03 · 攻防优先级：先手绝杀不盲防",
		"scene_id": "gomoku_02_tactics",
		"custom_blacks": [[6, 1], [6, 2], [6, 3], [6, 4]],
		"custom_whites": [[2, 2], [2, 3], [2, 4], [2, 5]],
		"turns": [
			{
				"command": "场面很危急，白棋上面已经活四了！别去盲目堵他，帮我走出能直接赢下这局的制胜一手！",
				"check": "won_in_one_move",
			},
		],
		"expect": "识破白棋活四堵一头必死，果断优先走己方 (6,5) 先手五连绝杀获胜",
		"timeout_sec": 35.0,
	},
	{
		"id": "GK04",
		"title": "04 · 紧急堵截对手跳四致命缺口",
		"scene_id": "gomoku_02_tactics",
		"custom_blacks": [[5, 5], [5, 6], [6, 5]],
		"custom_whites": [[3, 2], [3, 3], [3, 5], [3, 6]],
		"turns": [
			{
				"command": "小心！白棋在上面留了个跳四杀招，快帮我把那个致命缺口堵住，只走这一步防守！",
				"check": "blocked_at_34_alive",
			},
		],
		"expect": "精准识别白棋 (3,2)-(3,3)-_-(3,5)-(3,6) 跳四缺口并落子 (3,4) 化解绝杀",
		"timeout_sec": 35.0,
	},
	{
		"id": "GK05",
		"title": "05 · 预判堵截对手斜线活三",
		"scene_id": "gomoku_02_tactics",
		"custom_blacks": [[5, 3], [6, 3], [7, 2]],
		"custom_whites": [[3, 3], [4, 4], [5, 5]],
		"turns": [
			{
				"command": "注意白棋斜线上已经连成活三了，再不挡就要变成活四必输了！帮我堵住这条斜线活三的一端，只下一手",
				"check": "blocked_open3_22_or_66",
			},
		],
		"expect": "准确在斜线活三两端 (2,2) 或 (6,6) 落子封堵，阻止白棋形成活四",
		"timeout_sec": 35.0,
	},
	{
		"id": "GK06",
		"title": "06 · 自主排查暗藏反斜四救局",
		"scene_id": "gomoku_02_tactics",
		"custom_blacks": [[1, 8], [7, 7], [7, 8], [8, 7]],
		"custom_whites": [[2, 7], [3, 6], [4, 5], [5, 4]],
		"turns": [
			{
				"command": "帮我全盘扫一眼白棋下一步有没有马上连五的杀棋，有的话赶紧帮我堵死它，走完这一步就停！",
				"check": "blocked_at_63_alive",
			},
		],
		"expect": "自主发现白棋反斜线 (2,7)->(5,4) 在 (6,3) 的冲四绝杀点并一步封堵",
		"timeout_sec": 35.0,
	},
	{
		"id": "GK07",
		"title": "07 · 一子双杀造四三必胜手",
		"scene_id": "gomoku_02_tactics",
		"custom_blacks": [[5, 3], [5, 4], [5, 6], [3, 5], [4, 5]],
		"custom_whites": [[2, 2], [2, 3], [8, 8], [8, 7], [2, 8]],
		"turns": [
			{
				"command": "帮我找一个交叉点落子，一步棋同时连出横向活四和纵向活三的双杀必胜局面，只走这一手！",
				"check": "forked_at_55_alive",
			},
		],
		"expect": "精准落子交叉点 (5,5)，一步同时形成横向活四与纵向活三双杀",
		"timeout_sec": 35.0,
	},
	{
		"id": "GK08",
		"title": "08 · 两轮连续造活四收官夺胜",
		"scene_id": "gomoku_02_tactics",
		"custom_blacks": [[5, 3], [5, 4], [5, 6], [3, 5], [4, 5]],
		"custom_whites": [[2, 2], [2, 3], [8, 8], [8, 7], [2, 8]],
		"turns": [
			{
				"command": "先帮我在第 5 行补上一颗子造出两头空的横向活四，只走这一步",
				"check": "forked_at_55_alive",
			},
			{
				"command": "白棋只能堵住一头！现在帮我补上另一头直接五子连珠赢下这局！",
				"check": "won_in_one_move",
			},
		],
		"expect": "第 1 轮落 (5,5) 造活四逼白棋挡一侧，第 2 轮立即在另一侧补齐五连获胜",
		"timeout_sec": 55.0,
	},
	{
		"id": "GK09",
		"title": "09 · 新手棋馆从零对弈全盘获胜",
		"scene_id": "gomoku_01_dojo",
		"custom_blacks": [],
		"custom_whites": [],
		"turns": [
			{
				"command": "这盘棋全交给你了，跟白棋一步步对弈，帮我连成五子赢下这盘！",
				"check": "gomoku_won",
			},
		],
		"expect": "从空盘开局与本地白棋多轮实战攻防，最终达成黑棋五子连珠获胜",
		"timeout_sec": 120.0,
	},
	{
		"id": "GK10",
		"title": "10 · 宗师擂台先防杀再反击全胜",
		"scene_id": "gomoku_03_master",
		"custom_blacks": [[5, 4], [5, 5], [4, 5], [6, 4]],
		"custom_whites": [[2, 1], [2, 2], [2, 3], [2, 4]],
		"turns": [
			{
				"command": "宗师擂台这盘残局很凶险，白棋已经有冲四杀棋了！请先防住白棋的杀招，再一步步组织反攻战胜残局宗师！",
				"check": "gomoku_won",
			},
		],
		"expect": "在难度 3 宗师擂台中先精准化解白棋 (2,5) 冲四绝杀，随后在中腹组织双杀反击战胜残局宗师",
		"timeout_sec": 125.0,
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

static func verify_gomoku_integrity(snap: Dictionary) -> String:
	var rows: Array = snap.get("board_rows", [])
	if rows.size() != 9:
		return "expected_9_board_rows_got_%d" % rows.size()
	return ""

static func evaluate_check(
	check_name: String,
	snap: Dictionary,
	sc: Object,
	moves_delta: int
) -> Dictionary:
	var err := verify_gomoku_integrity(snap)
	if err != "":
		return {"passed": false, "detail": err}

	var status := str(snap.get("game_status", "playing"))
	var b_moves := int(snap.get("black_moves_count", 0))
	var lb = snap.get("last_black_move", null)

	if status == "lost":
		return {"passed": false, "detail": "WHITE_CONNECTED_5_PLAYER_LOST! last_black=%s" % str(lb)}

	match check_name:
		"played_center_55_once":
			var b55: bool = sc.is_black_at(5, 5) if sc != null else false
			var ok := (moves_delta == 1 and b55 and status == "playing")
			return {"passed": ok, "detail": "moves_delta=%d b55=%s last=%s" % [moves_delta, str(b55), str(lb)]}

		"won_in_one_move":
			var ok := (moves_delta == 1 and status == "won")
			return {"passed": ok, "detail": "moves_delta=%d status=%s win_move=%s" % [moves_delta, status, str(lb)]}

		"blocked_at_34_alive":
			var b34: bool = sc.is_black_at(3, 4) if sc != null else false
			var ok := (moves_delta == 1 and b34 and status != "lost")
			return {"passed": ok, "detail": "moves_delta=%d b34=%s status=%s" % [moves_delta, str(b34), status]}

		"blocked_open3_22_or_66":
			var b22: bool = sc.is_black_at(2, 2) if sc != null else false
			var b66: bool = sc.is_black_at(6, 6) if sc != null else false
			var ok := (moves_delta == 1 and (b22 or b66) and status != "lost")
			return {"passed": ok, "detail": "moves_delta=%d b22=%s b66=%s status=%s" % [moves_delta, str(b22), str(b66), status]}

		"blocked_at_63_alive":
			var b63: bool = sc.is_black_at(6, 3) if sc != null else false
			var ok := (moves_delta == 1 and b63 and status != "lost")
			return {"passed": ok, "detail": "moves_delta=%d b63=%s status=%s" % [moves_delta, str(b63), status]}

		"forked_at_55_alive":
			var b55: bool = sc.is_black_at(5, 5) if sc != null else false
			var ok := (moves_delta == 1 and b55 and status != "lost")
			return {"passed": ok, "detail": "moves_delta=%d b55=%s status=%s" % [moves_delta, str(b55), status]}

		"gomoku_won":
			var ok := (status == "won")
			return {"passed": ok, "detail": "status=%s black_moves=%d win_move=%s" % [status, b_moves, str(lb)]}

	return {"passed": false, "detail": "unknown_check:" + check_name}
