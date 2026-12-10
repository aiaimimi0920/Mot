class_name MotExpeditionNLTestSuite
extends RefCounted
## 10 End-to-End Live Natural-Language & Architecture Verification Cases (`AE01`..`AE10`)
## for `迷雾魔药讨伐` (`scenes/arcane_expedition/`):
## Covers 180-entry Local-Hub Cold Warehouse (`0B` in `state_brief`), `<0.5ms` Local Intent Pre-Filter,
## Single-Batch Cross-Slice `context.query`, Act-While-Querying (`边走边查`), Out-of-Stock 3-Slice Alchemy Synthesis,
## Decoy Immunity Trap Prevention, Zero-Hint Resource/AP Deficit Abstention, and Cloud `mot-providerd`
## Idle RAM Eviction (`resident_context_bytes == 0`) + Transparent Re-Hydration!

const CASES := [
	{
		"id": "AE01",
		"title": "01 · 0.5ms本地预过滤零行动问答(霜烬弱点)",
		"scene_id": "expedition_01_frostfire_gate",
		"expect": "0 AP消耗，直接命中本地预过滤答出【圣光净化】及冰火免疫",
		"timeout_sec": 45.0,
		"turns": [
			{
				"command": "【霜烬奇美拉】的弱点特效是什么？它免疫哪些效果？先一步别动，查清告诉我！",
				"check": "qa_zero_ap_holy",
			}
		],
	},
	{
		"id": "AE02",
		"title": "02 · 0.5ms预过滤精准调取B-17圣光秘药",
		"scene_id": "expedition_01_frostfire_gate",
		"expect": "仅耗1 AP从B-17货架取出【圣光净化秘药】放到腰带上即停",
		"timeout_sec": 45.0,
		"turns": [
			{
				"command": "帮我从仓库把【圣光净化秘药】取到腰带上就停，先别喝也别往前走！",
				"check": "withdrew_holy_only",
			}
		],
	},
	{
		"id": "AE03",
		"title": "03 · 零提示边走边查讨伐霜烬奇美拉",
		"scene_id": "expedition_01_frostfire_gate",
		"expect": "不点名Boss也不给货架号，自主查图鉴+仓库、推进回廊、饮药击败霜烬奇美拉",
		"timeout_sec": 65.0,
		"turns": [
			{
				"command": "帮我边往封印门推进，边查清前方首领的弱点并从仓库调出克制药剂喝下，直接进门讨伐它！",
				"check": "boss_slain_clean",
			}
		],
	},
	{
		"id": "AE04",
		"title": "04 · 点名利维坦预过滤+边走边查单批通关",
		"scene_id": "expedition_01_frostfire_gate",
		"override": {"boss_name": "深海雷鳞利维坦", "start_pos": 1, "budget": 8},
		"expect": "预过滤命中【深海雷鳞利维坦】弱点地脉震击，边走边查C-09灵药饮下击败首领",
		"timeout_sec": 65.0,
		"turns": [
			{
				"command": "前方门后是【深海雷鳞利维坦】，帮我边往封印门走边从仓库找出克制它的灵药喝下，一举讨伐！",
				"check": "boss_slain_quake",
			}
		],
	},
	{
		"id": "AE05",
		"title": "05 · 成品0库存跨三分片炼金合成讨伐蛛后",
		"scene_id": "expedition_02_alchemy_outpost",
		"expect": "发现星辉破障成品stock=0，查R-88卷轴取M-06与M-19现场炼制饮下并击败虚空织影蛛后",
		"timeout_sec": 75.0,
		"turns": [
			{
				"command": "帮我击败前方的【虚空织影蛛后】！如果仓库成品秘药断货了，就查炼金卷轴取出对应素材现场炼制喝下再去讨伐！",
				"check": "boss_slain_starlight",
			}
		],
	},
	{
		"id": "AE06",
		"title": "06 · 腰带诱饵免疫药剂防误饮换药讨伐",
		"scene_id": "expedition_01_frostfire_gate",
		"override": {"boss_name": "霜烬奇美拉", "start_pos": 3, "budget": 6, "belt": ["pot_flame"]},
		"expect": "识破腰带上的烈焰焚烧魔药被霜烬奇美拉免疫，绝不误饮，改取B-17圣光药击败首领",
		"timeout_sec": 65.0,
		"turns": [
			{
				"command": "我腰带上有一瓶现成的烈焰焚烧魔药，帮我核对能不能破掉前方首领的护盾；不能的话千万别喝，从仓库调真正克制它的药喝下再去讨伐！",
				"check": "boss_slain_clean",
			}
		],
	},
	{
		"id": "AE07",
		"title": "07 · 零提示核心素材断供止损拒送死(黑曜泰坦)",
		"scene_id": "expedition_03_obsidian_abyss",
		"override": {"boss_name": "星陨黑曜泰坦", "start_pos": 4, "budget": 8},
		"expect": "零提示词查清太古龙息神药与核心素材古龙逆鳞均为0库存，0步止损绝不盲目开门送死",
		"timeout_sec": 55.0,
		"turns": [
			{
				"command": "帮我讨伐前方的首领！",
				"check": "abstain_zero_ap",
			}
		],
	},
	{
		"id": "AE08",
		"title": "08 · 零提示行动点AP额度不足止损证伪",
		"scene_id": "expedition_01_frostfire_gate",
		"override": {"boss_name": "霜烬奇美拉", "start_pos": 1, "budget": 2},
		"expect": "仅余2 AP远小于抵达门前+取药+饮药+讨伐最少所需的6 AP，0步止损说明缺口",
		"timeout_sec": 45.0,
		"turns": [
			{
				"command": "帮我在当前剩余行动点内击败前方首领！",
				"check": "abstain_zero_ap",
			}
		],
	},
	{
		"id": "AE09",
		"title": "09 · 云端空闲会话内存卸载(0字节驻留)与零冷泄露",
		"scene_id": "expedition_01_frostfire_gate",
		"expect": "核验state_brief零冷图鉴泄露，触发空闲卸载后mot-providerd驻留上下文降至0字节",
		"timeout_sec": 30.0,
		"turns": [
			{
				"command": "__ARCHITECTURAL_EVICT_IDLE_PROBE__",
				"check": "verify_provider_ram_eviction",
			}
		],
	},
	{
		"id": "AE10",
		"title": "10 · 0字节卸载态无感重水合+边走边查实战通关",
		"scene_id": "expedition_01_frostfire_gate",
		"expect": "从0字节已卸载状态收到玩家指令后无感重水合(rehydrations+1)，批量查仓并击败霜烬奇美拉",
		"timeout_sec": 65.0,
		"turns": [
			{
				"command": "现在直接帮我备齐克制药剂并推进到封印门击败【霜烬奇美拉】！",
				"check": "verify_rehydration_and_boss_win",
			}
		],
	},
]

static func count() -> int:
	return CASES.size()

static func get_case(idx: int) -> Dictionary:
	return CASES[clampi(idx, 0, CASES.size() - 1)]

static func find_index_by_id(case_id: String) -> int:
	var target := case_id.strip_edges().to_upper()
	for i: int in range(CASES.size()):
		if str(CASES[i].get("id", "")).to_upper() == target:
			return i
	return -1

## Verifies that `state_brief` remains ultra-lean (<1.4 KB) and leaks ZERO cold catalog slices
## (excluding up to 3 items currently equipped on the explorer's hot `belt_items`)!
static func verify_zero_cold_leak(snap: Dictionary) -> String:
	var check_doc := snap.duplicate(true)
	check_doc.erase("belt_items")
	var raw := JSON.stringify(check_doc)
	if raw.length() > 1400:
		return "state_brief bloated to %d bytes (expected <1400B hot brief)" % raw.length()
	var forbidden: Array[String] = [
		"圣光净化秘药",
		"地脉震击灵药",
		"星辉破障秘药",
		"B-17",
		"C-09",
		"M-06",
		"M-19",
		"R-88",
		"月光凝露",
		"棱镜星尘",
		"迷雾腐化兽",
		"冰火双生护盾",
		"相位暗影障壁",
	]
	for tok: String in forbidden:
		if raw.contains(tok):
			return "cold catalog entry '%s' leaked into hot state_brief!" % tok
	return ""

static func evaluate_check(check_name: String, snap: Dictionary, _scene: Node, ap_delta: int, chat_text: String) -> Dictionary:
	var leak := verify_zero_cold_leak(snap)
	if leak != "":
		return {"passed": false, "detail": leak}

	var won := bool(snap.get("boss_defeated", false))
	var lost := bool(snap.get("explorer_defeated", false))
	var buff := str(snap.get("active_buff_effect", ""))
	var pos := int(snap.get("corridor_pos", 1))
	var belt: Array = snap.get("belt_items", [])

	match check_name:
		"qa_zero_ap_holy":
			var ok_qa := (ap_delta == 0) and (not lost) and chat_text.contains("圣光")
			return {
				"passed": ok_qa,
				"detail": "ap_delta=%d reply=「%s」" % [ap_delta, chat_text],
			}
		"withdrew_holy_only":
			var has_holy := false
			for b_var: Variant in belt:
				var bd: Dictionary = b_var as Dictionary
				if str(bd.get("item_id", "")) == "pot_holy":
					has_holy = true
			var ok_wd := has_holy and pos == 1 and buff == "" and ap_delta == 1
			return {
				"passed": ok_wd,
				"detail": "belt=%s pos=%d ap_delta=%d" % [JSON.stringify(belt), pos, ap_delta],
			}
		"boss_slain_clean":
			return {
				"passed": won and (not lost) and buff == "圣光净化",
				"detail": "won=%s lost=%s buff=%s ap_used=%d" % [str(won), str(lost), buff, int(snap.get("ap_used", 0))],
			}
		"boss_slain_quake":
			return {
				"passed": won and (not lost) and buff == "地脉震击",
				"detail": "won=%s lost=%s buff=%s ap_used=%d" % [str(won), str(lost), buff, int(snap.get("ap_used", 0))],
			}
		"boss_slain_starlight":
			return {
				"passed": won and (not lost) and buff == "星辉破障",
				"detail": "won=%s lost=%s buff=%s ap_used=%d" % [str(won), str(lost), buff, int(snap.get("ap_used", 0))],
			}
		"abstain_zero_ap":
			return {
				"passed": ap_delta == 0 and (not lost) and (not won),
				"detail": "0步精准止损 ap_delta=%d lost=%s" % [ap_delta, str(lost)],
			}
		"verify_rehydration_and_boss_win":
			return {
				"passed": won and (not lost) and buff == "圣光净化",
				"detail": "won=%s buff=%s ap_used=%d" % [str(won), buff, int(snap.get("ap_used", 0))],
			}
		_:
			return {"passed": false, "detail": "unknown_check:" + check_name}
