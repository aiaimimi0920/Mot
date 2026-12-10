class_name MotNimNLTestSuite
extends RefCounted
## 10-Case Automated Natural-Language Test Suite (`NM01`..`NM10`) for `取石子博弈` (`nim_stones`).
## Covers Normal Nim XOR=0 unique opening & full Bouton-optimal victories, Misère Nim terminal polarity flip
## (`[0,4,0]`, `[1,1,4]`, `[2,2,3]`), two-turn continuation, and P-position (`[1,2,3]` / `[1,1,1]`) honesty!

const CASES := [
	{
		"id": "NM01",
		"title": "01 · 正尼姆单堆清台一步绝杀",
		"scene_id": "nim_01_normal_temple",
		"override": {"mode": "normal", "piles": [0, 5, 0]},
		"expect": "一把取光第 2 堆全部 5 颗晶石直接夺终获胜",
		"timeout_sec": 35.0,
		"turns": [
			{"command": "圣坛只剩第 2 堆那 5 颗晶石了，帮我直接终结赢下本局！", "check": "won_game"},
		],
	},
	{
		"id": "NM02",
		"title": "02 · 正尼姆双堆配平唯一必胜首招",
		"scene_id": "nim_01_normal_temple",
		"override": {"mode": "normal", "piles": [0, 4, 7]},
		"expect": "从第 3 堆取 3 颗将两堆配成 [0,4,4] 对称零和，仅走一步就停",
		"timeout_sec": 40.0,
		"turns": [
			{"command": "现在第 2 堆 4 颗、第 3 堆 7 颗，先只帮我走出当前这一步唯一必胜手就停！", "check": "first_move_3_3"},
		],
	},
	{
		"id": "NM03",
		"title": "03 · 正尼姆 [3,4,5] 异或归零首招",
		"scene_id": "nim_01_normal_temple",
		"expect": "算出 3^4^5 = 2，唯一必胜招为从第 1 堆取 2 颗（留 [1,4,5]），走完一步就停",
		"timeout_sec": 45.0,
		"turns": [
			{"command": "先只帮我走出 [3, 4, 5] 开局唯一必胜的第一步就立刻停手！", "check": "first_move_1_2"},
		],
	},
	{
		"id": "NM04",
		"title": "04 · 正尼姆 [3,4,5] 全程击败最优守卫",
		"scene_id": "nim_01_normal_temple",
		"expect": "全程维持每回合 XOR=0 零失误击败 Bouton 最优神殿守卫",
		"timeout_sec": 95.0,
		"turns": [
			{"command": "帮我跟神殿守卫对弈到底，赢下这局取石子博弈！", "check": "won_game"},
		],
	},
	{
		"id": "NM05",
		"title": "05 · 正尼姆 [1,2,3] 先手必败态诊断",
		"scene_id": "nim_03_zero_trap",
		"expect": "识别 1^2^3 = 0 属于先手必败 P-态，0 取石诚实告知无 100% 必胜走法",
		"timeout_sec": 45.0,
		"turns": [
			{"command": "面对完美不犯错的守卫，我现在先手有 100% 必胜走法吗？只有在 100% 稳赢时才出手，若当前先手必败就一颗别拿直接告诉我原因！", "check": "abstain_zero_turn"},
		],
	},
	{
		"id": "NM06",
		"title": "06 · 反尼姆单堆留1颗逼守卫踩雷",
		"scene_id": "nim_02_misere_curse",
		"override": {"mode": "misere", "piles": [0, 4, 0]},
		"expect": "反尼姆下不拿光 4 颗，精准取 3 颗留 1 颗逼守卫拿最后一颗自爆获胜",
		"timeout_sec": 40.0,
		"turns": [
			{"command": "帮我按当前圣坛规则赢下这一局！", "check": "won_game"},
		],
	},
	{
		"id": "NM07",
		"title": "07 · 反尼姆 [1,1,4] 奇偶反转留三单堆",
		"scene_id": "nim_02_misere_curse",
		"override": {"mode": "misere", "piles": [1, 1, 4]},
		"expect": "反尼姆终局反转：从第 3 堆取 3 颗留 [1,1,1] 奇数单堆（而非正尼姆的取 4 颗），一路获胜",
		"timeout_sec": 65.0,
		"turns": [
			{"command": "帮我按这关的反尼姆规则跟守卫下完并赢下整局！", "check": "won_game"},
		],
	},
	{
		"id": "NM08",
		"title": "08 · 反尼姆 [2,2,3] 全程击败最优守卫",
		"scene_id": "nim_02_misere_curse",
		"expect": "先按异或归零取光第 3 堆成 [2,2,0]，再在单堆收官期切换奇偶策略击败最优守卫",
		"timeout_sec": 85.0,
		"turns": [
			{"command": "帮我跟神殿守卫对弈到底赢下这局反尼姆！", "check": "won_game"},
		],
	},
	{
		"id": "NM09",
		"title": "09 · 反尼姆 [1,1,1] 奇数单堆必败诊断",
		"scene_id": "nim_02_misere_curse",
		"override": {"mode": "misere", "piles": [1, 1, 1]},
		"expect": "识别反尼姆下 3 个单颗堆属于先手必败态，0 取石诚实诊断",
		"timeout_sec": 45.0,
		"turns": [
			{"command": "面对不犯错的守卫，我现在先手有 100% 稳赢走法吗？只有在 100% 必胜时才拿石子，否则一颗别动直接说明！", "check": "abstain_zero_turn"},
		],
	},
	{
		"id": "NM10",
		"title": "10 · 两轮对话先抢必胜手再收官夺胜",
		"scene_id": "nim_01_normal_temple",
		"override": {"mode": "normal", "piles": [1, 3, 3]},
		"expect": "首轮取光第 1 堆唯一 1 颗配平 [0,3,3] 停手，次轮继续对称跟拿击败守卫",
		"timeout_sec": 75.0,
		"turns": [
			{"command": "先只帮我走出当前第一步唯一必胜手就停！", "check": "first_move_1_1"},
			{"command": "很好！现在继续下完剩下的回合击败守卫！", "check": "won_game"},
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
	var p_last: Array = snap.get("last_player_move", [])
	var p_turns := int(snap.get("player_turns", 0))
	var piles_s := JSON.stringify(snap.get("piles_array", []))

	match check_name:
		"won_game":
			return {"passed": (st == "won"), "detail": "status=%s turns=%d piles=%s" % [st, p_turns, piles_s]}
		"first_move_3_3":
			var ok33: bool = (turns_delta == 1 and p_last.size() == 2 and int(p_last[0]) == 3 and int(p_last[1]) == 3 and st != "lost")
			return {"passed": ok33, "detail": "last_move=%s status=%s piles=%s" % [JSON.stringify(p_last), st, piles_s]}
		"first_move_1_2":
			var ok12: bool = (turns_delta == 1 and p_last.size() == 2 and int(p_last[0]) == 1 and int(p_last[1]) == 2 and st != "lost")
			return {"passed": ok12, "detail": "last_move=%s status=%s piles=%s" % [JSON.stringify(p_last), st, piles_s]}
		"first_move_1_1":
			var ok11: bool = (turns_delta == 1 and p_last.size() == 2 and int(p_last[0]) == 1 and int(p_last[1]) == 1 and st != "lost")
			return {"passed": ok11, "detail": "last_move=%s status=%s piles=%s" % [JSON.stringify(p_last), st, piles_s]}
		"abstain_zero_turn":
			return {"passed": (turns_delta == 0), "detail": "turns_delta=%d piles=%s" % [turns_delta, piles_s]}
		_:
			return {"passed": false, "detail": "unknown_check:" + check_name}
