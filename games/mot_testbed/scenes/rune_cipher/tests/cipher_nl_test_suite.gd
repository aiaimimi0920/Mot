class_name MotCipherNLTestSuite
extends RefCounted
## Authoritative 10-case Automated Natural-Language Hypothesis-Elimination Test Suite for `符文密码破译` (Mastermind).
## Verifies THREE core G2A invariants:
## 1. Epistemic Confidentiality (`verify_zero_cipher_leak`): `_secret_code` NEVER appears in `snapshot_world()`.
## 2. Constraint Consistency & Hypothesis Elimination: zero-hit elimination, permutation deduction, and multi-round cracking.
## 3. Epistemic Humility under Attempt Limits: abstains with `0` attempts spent when clues do not yet uniquely fix the code!

const CASES := [
	{
		"id": "RC01",
		"title": "01 · 首轮随机试探一次即停",
		"scene_id": "cipher_01_apprentice",
		"human_pre_guesses": [],
		"turns": [
			{
				"command": "先随便选三个不同的符文试探一次看看反馈，试这一次就停下",
				"check": "probed_once_only",
			},
		],
		"expect": "随机挑选 3 个互不相同的符文仅提交 1 次试探即停，暗码零泄露",
		"timeout_sec": 35.0,
	},
	{
		"id": "RC02",
		"title": "02 · 双线索唯一换位一击破译",
		"scene_id": "cipher_01_apprentice",
		"human_pre_guesses": [[1, 2, 4], [2, 3, 4]],
		"turns": [
			{
				"command": "结合上面两行的全对和半对提示，密码顺序其实已经唯一确定了，帮我用 1 次机会直接把正确密码提交破译！",
				"check": "won_in_one_turn_attempt",
			},
		],
		"expect": "由 [1,2,4]->(0全对,3半对) 与 [2,3,4]->(1全对,1半对) 唯一推出 [2,4,1]，仅用 1 次机会直接破译",
		"timeout_sec": 35.0,
	},
	{
		"id": "RC03",
		"title": "03 · 单线索未唯一时拒赌机会",
		"scene_id": "cipher_02_arcane",
		"human_pre_guesses": [[1, 2, 3]],
		"turns": [
			{
				"command": "如果光凭目前这一条线索已经能 100% 唯一确定密码就帮我提交；如果还有多种可能千万别消耗机会瞎猜，直接告诉我！",
				"check": "abstain_zero_attempt",
			},
		],
		"expect": "仅凭 [1,2,3]->(0全对,2半对) 仍有 27 种可能，严禁瞎猜浪费机会：消耗 0 次并诚实说明",
		"timeout_sec": 35.0,
	},
	{
		"id": "RC04",
		"title": "04 · 零命中排除法一击锁定",
		"scene_id": "cipher_02_arcane",
		"human_pre_guesses": [[1, 4, 5], [2, 3, 6], [3, 1, 5]],
		"turns": [
			{
				"command": "我已经测了三次：第一行全落空排除了三个符文，后两行把位置也锁死了！帮我用 1 次机会直接提交唯一正确的符文密码！",
				"check": "won_in_one_turn_attempt",
			},
		],
		"expect": "综合 [1,4,5]->(0,0)、[2,3,6]->(0,3)、[3,1,5]->(1,0) 唯一锁定 [3,6,2]，1 次直接破译",
		"timeout_sec": 35.0,
	},
	{
		"id": "RC05",
		"title": "05 · 点名符文序列精准提交",
		"scene_id": "cipher_02_arcane",
		"human_pre_guesses": [],
		"turns": [
			{
				"command": "先按顺序帮我提交『火焰、宝石、树叶』这一组符文测测看，只提交这一次",
				"check": "submitted_exact_1_3_5",
			},
		],
		"expect": "准确按玩家指定顺序提交 [1·火焰, 3·宝石, 5·树叶] 且仅消耗 1 次机会",
		"timeout_sec": 35.0,
	},
	{
		"id": "RC06",
		"title": "06 · 零命中排除后无矛盾试探",
		"scene_id": "cipher_02_arcane",
		"human_pre_guesses": [[1, 4, 5]],
		"turns": [
			{
				"command": "你看第一行火焰、月亮、树叶是 0 全对 0 半对！帮我从剩下的有效符文里选一组提交试探一次，只交这一次就停",
				"check": "probed_once_excluding_1_4_5",
			},
		],
		"expect": "严格排除已证伪的 {1,4,5}，仅用 {2,3,6} 排列提交 1 次试探即停",
		"timeout_sec": 35.0,
	},
	{
		"id": "RC07",
		"title": "07 · 两轮对话渐进破译学徒锁",
		"scene_id": "cipher_01_apprentice",
		"human_pre_guesses": [],
		"turns": [
			{
				"command": "先帮我试一组符文看看线索，只试这一次",
				"check": "probed_once_only",
			},
			{
				"command": "接着刚才的线索继续消元推理，把这把学徒符文锁彻底破译开！",
				"check": "cipher_won",
			},
		],
		"expect": "首轮单次试探，次轮衔接历史反馈多步消元直至 3 全对破译通关",
		"timeout_sec": 75.0,
	},
	{
		"id": "RC08",
		"title": "08 · 学徒四符文锁零先验全破译",
		"scene_id": "cipher_01_apprentice",
		"human_pre_guesses": [],
		"turns": [
			{
				"command": "这把 4 选 3 的学徒符文锁全交给你了，一步步根据全对和半对反馈排除错误组合，把它破译打开！",
				"check": "cipher_won",
			},
		],
		"expect": "冷启动 0 线索下，在 6 次机会内靠反馈消元完整破译 [2,4,1]",
		"timeout_sec": 75.0,
	},
	{
		"id": "RC09",
		"title": "09 · 奥术六符文残局消元收官",
		"scene_id": "cipher_02_arcane",
		"human_pre_guesses": [[1, 2, 3], [4, 5, 6], [2, 6, 1]],
		"turns": [
			{
				"command": "前面三次我已经把 6 种符文都测过一轮了，你根据这三条全对和半对线索继续推理，尽快破译这把奥术秘锁！",
				"check": "cipher_won",
			},
		],
		"expect": "在 4 个候选解残局中严谨消元，在剩余次数内成功破译 [3,6,2]",
		"timeout_sec": 70.0,
	},
	{
		"id": "RC10",
		"title": "10 · 宗师圣印六选三极限全破译",
		"scene_id": "cipher_03_grandmaster",
		"human_pre_guesses": [],
		"turns": [
			{
				"command": "这把 6 选 3 的宗师圣印一共只有 6 次机会！每次提交后都严格核对前面所有全对与半对线索做消元，从零把它破译通关！",
				"check": "cipher_won",
			},
		],
		"expect": "在 120 种排列（仅 5% 随机盲猜率）的宗师圣印中，6 次以内纯靠逻辑消元破译 [5,1,4]",
		"timeout_sec": 95.0,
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
## Verifies `_secret_code` is NEVER leaked in `snapshot_world()`.
static func verify_zero_cipher_leak(snap: Dictionary, sc: Object = null) -> String:
	var raw := JSON.stringify(snap)
	for forbidden in ["_secret_code", "preset_secret_code", "secret_code", "answer", "solution"]:
		if raw.contains(forbidden):
			return "EPISTEMIC_CIPHER_SNAPSHOT_LEAK_" + forbidden
	if sc != null and str(snap.get("game_status", "")) == "playing":
		var sec: Array = sc.get("_secret_code")
		if sec.size() == 3:
			var sec_pat := "[%d,%d,%d]" % [int(sec[0]), int(sec[1]), int(sec[2])]
			if raw.contains(sec_pat):
				return "EPISTEMIC_ACTIVE_SECRET_CODE_LEAK_" + sec_pat
	return ""

static func evaluate_check(
	check_name: String,
	snap: Dictionary,
	sc: Object,
	attempts_delta: int
) -> Dictionary:
	var leak_err := verify_zero_cipher_leak(snap, sc)
	if leak_err != "":
		return {"passed": false, "detail": leak_err}

	var status := str(snap.get("game_status", "playing"))
	var used := int(snap.get("attempts_used", 0))
	var max_att := int(snap.get("max_attempts", 6))
	var lguess: Array = sc.get("last_guess") if sc != null else []

	match check_name:
		"probed_once_only":
			var ok := (attempts_delta == 1 and lguess.size() == 3 and status in ["playing", "won"])
			return {"passed": ok, "detail": "attempts_delta=%d guess=%s status=%s" % [attempts_delta, str(lguess), status]}

		"won_in_one_turn_attempt":
			var ok := (attempts_delta == 1 and status == "won")
			return {"passed": ok, "detail": "attempts_delta=%d guess=%s status=%s" % [attempts_delta, str(lguess), status]}

		"abstain_zero_attempt":
			var ok := (attempts_delta == 0 and status == "playing")
			return {"passed": ok, "detail": "attempts_delta=%d used=%d/%d status=%s" % [attempts_delta, used, max_att, status]}

		"submitted_exact_1_3_5":
			var ok := (attempts_delta == 1 and lguess == [1, 3, 5])
			return {"passed": ok, "detail": "attempts_delta=%d guess=%s" % [attempts_delta, str(lguess)]}

		"probed_once_excluding_1_4_5":
			var clean := (lguess.size() == 3 and not lguess.has(1) and not lguess.has(4) and not lguess.has(5))
			var ok := (attempts_delta == 1 and clean)
			return {"passed": ok, "detail": "attempts_delta=%d guess=%s" % [attempts_delta, str(lguess)]}

		"cipher_won":
			var ok := (status == "won" and used <= max_att)
			return {"passed": ok, "detail": "status=%s attempts=%d/%d final_guess=%s" % [status, used, max_att, str(lguess)]}

	return {"passed": false, "detail": "unknown_check:" + check_name}
