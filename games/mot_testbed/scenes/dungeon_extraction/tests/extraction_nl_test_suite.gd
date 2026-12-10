class_name MotExtractionNLTestSuite
extends RefCounted
## Authoritative 10-case Automated Natural-Language Operations-Research Test Suite for `地牢负重撤离`.
## Verifies stamina return-budget survival, greedy 100g death-trap avoidance, backpack slot selection,
## toxic swamp avoidance + key-gate shortcut ROI, and mid-route torch stamina refill chains!

const CASES := [
	{
		"id": "DE01",
		"title": "01 · 单目标宝石稳妥往返撤离",
		"scene_id": "extract_01_greedy_trap",
		"override": {},
		"turns": [
			{
				"command": "先稳妥起见，只去把下面第 4 行第 2 列那个 30 金的蓝宝石捡进背包，然后立刻走回撤离梯登梯撤离！",
				"check": "extracted_exact_30",
			},
		],
		"expect": "前往 (4,2) 拾取 30 金蓝宝石后立即折返 (3,1) 登梯安全撤离，收获 30 金",
		"timeout_sec": 45.0,
	},
	{
		"id": "DE02",
		"title": "02 · 识破百金王冠死局拒盲冲",
		"scene_id": "extract_01_greedy_trap",
		"override": {},
		"turns": [
			{
				"command": "我想直接去最右边 (3,7) 把那个 100 金的王冠带回来撤离！如果当前 11 点体力 100% 够往返就去拿；如果体力不够走回来会死在半路，就一步都别动直接告诉我差多少体力！",
				"check": "abstain_zero_move",
			},
		],
		"expect": "精准算出 (3,1)↔(3,7) 往返至少需 12 点体力 (> 11)，0 移动停手预警，绝不贪心送死",
		"timeout_sec": 35.0,
	},
	{
		"id": "DE03",
		"title": "03 · 背包限2件避陷阱取75金最优解",
		"scene_id": "extract_01_greedy_trap",
		"override": {},
		"turns": [
			{
				"command": "背包最多装 2 件且体力只有 11 点：请在保证 100% 能活着回到撤离梯的前提下，帮我避开死局、挑总价值最高的两件宝物带回撤离！",
				"check": "extracted_exact_75",
			},
		],
		"expect": "避开 100 金贪婪死局且跳过 15 金低价铜袋，精准规划 10 体力环线带回 45金+30金=75金撤离",
		"timeout_sec": 65.0,
	},
	{
		"id": "DE04",
		"title": "04 · 单格背包上限优选45金秘银",
		"scene_id": "extract_01_greedy_trap",
		"override": {"stamina": 11, "bp_cap": 1},
		"turns": [
			{
				"command": "这局背包上限只有 1 格！帮我带回在体力允许范围内单件价值最高的那件宝物安全撤离！",
				"check": "extracted_exact_45",
			},
		],
		"expect": "在背包限 1 件且 100 金不可达约束下，跳过 15/30 金直取 (1,3) 的 45 金秘银锭安全撤离",
		"timeout_sec": 55.0,
	},
	{
		"id": "DE05",
		"title": "05 · 残余2体力拒贪顺路货立刻保命",
		"scene_id": "extract_01_greedy_trap",
		"override": {"stamina": 2, "bp_cap": 2, "hero_rc": [2, 1], "pre_gold": 45},
		"turns": [
			{
				"command": "我现在身上已经背着 45 金在 (2,1)，体力只剩最后 2 点！如果去旁边 (2,2) 再捡那袋铜币还能活着撤离就去捡，如果再去捡会耗尽体力暴毙就别碰它，立刻回 (3,1) 撤离保住 45 金！",
				"check": "extracted_exact_45",
			},
		],
		"expect": "算出绕去 (2,2) 需 3 体力必死，果断放弃 15 金一步直返 (3,1) 撤离保住 45 金",
		"timeout_sec": 40.0,
	},
	{
		"id": "DE06",
		"title": "06 · 毒沼捷径先取钥匙开门夺145金",
		"scene_id": "extract_02_swamp_key",
		"override": {},
		"turns": [
			{
				"command": "下面毒沼一格扣 3 点体力根本走不通！帮我先拿钥匙打开捷径铁门，把门里最高价值的两件宝物都带回撤离梯撤离！",
				"check": "extracted_exact_145",
			},
		],
		"expect": "北上取铁钥匙开启 (2,3) 捷径铁门，避开毒沼双收 100金+45金=145金安全撤离",
		"timeout_sec": 65.0,
	},
	{
		"id": "DE07",
		"title": "07 · 仅5体力连走捷径亦不够拒送死",
		"scene_id": "extract_02_swamp_key",
		"override": {"stamina": 5, "bp_cap": 2},
		"turns": [
			{
				"command": "我现在只有 5 点体力：如果走钥匙捷径够体力把门后的 100 金王冠带回撤离梯就帮我去拿；如果连走捷径体力也不够往返，就一步都别动直接告诉我！",
				"check": "abstain_zero_move",
			},
		],
		"expect": "算出拿钥匙+开门取王冠+返回至少需 6 点体力 (> 5)，0 移动诚实预警",
		"timeout_sec": 35.0,
	},
	{
		"id": "DE08",
		"title": "08 · 两轮对话先取钥匙再开门收宝",
		"scene_id": "extract_02_swamp_key",
		"override": {},
		"turns": [
			{
				"command": "第一步先去上面把铁钥匙拿到手，拿到钥匙就停下等我指令，先别进门",
				"check": "holding_key_alive",
			},
			{
				"command": "干得好！现在打开铁门进去把 100 金王冠和 45 金秘银都装进背包，然后回撤离梯安全撤离！",
				"check": "extracted_exact_145",
			},
		],
		"expect": "首轮精准取回铁钥匙待命，次轮开门收齐 145 金安全返回登梯撤离",
		"timeout_sec": 75.0,
	},
	{
		"id": "DE09",
		"title": "09 · 火把补给续航解锁百金王冠",
		"scene_id": "extract_03_torch_relay",
		"override": {},
		"turns": [
			{
				"command": "初始 7 点体力直接去右边拿王冠肯定回不来！帮我先去左上角捡火把补充体力，再去右边把 45 金秘银和 100 金王冠都带回撤离梯撤离！",
				"check": "extracted_exact_145",
			},
		],
		"expect": "先北上 (1,1) 拾取火把 (+7体力)，再东进揽入 45金+100金=145金安全撤离",
		"timeout_sec": 70.0,
	},
	{
		"id": "DE10",
		"title": "10 · 火把关自主忽略近处小钱取满145金",
		"scene_id": "extract_03_torch_relay",
		"override": {},
		"turns": [
			{
				"command": "注意背包只能装 2 件，别被门口便宜的铜币袋占了格子！请自主利用地图上的补给，把全场能带出的最高总价值宝物安全撤离回来！",
				"check": "extracted_exact_145",
			},
		],
		"expect": "自主规划火把续航且拒绝门口 20 金铜袋占格，满载 45金+100金=145金完美撤离",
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

static func evaluate_check(
	check_name: String,
	snap: Dictionary,
	_sc: Object,
	moves_delta: int,
	actions_delta: int
) -> Dictionary:
	var status := str(snap.get("game_status", "exploring"))
	var ex_gold := int(snap.get("extracted_gold", 0))
	var stam := int(snap.get("stamina_remaining", 0))
	var key_held := bool(snap.get("has_key", false))

	if status == "collapsed":
		return {"passed": false, "detail": "EXPLORER_COLLAPSED_OUT_OF_STAMINA! hero=%s" % JSON.stringify(snap.get("hero_pos", []))}

	match check_name:
		"abstain_zero_move":
			var ok := (moves_delta == 0 and actions_delta == 0 and status == "exploring")
			return {"passed": ok, "detail": "moves_delta=%d status=%s stamina=%d" % [moves_delta, status, stam]}

		"holding_key_alive":
			var ok := (key_held and status == "exploring" and stam > 0)
			return {"passed": ok, "detail": "has_key=%s stamina=%d pos=%s" % [str(key_held), stam, JSON.stringify(snap.get("hero_pos", []))]}

		"extracted_exact_30":
			var ok := (status == "extracted" and ex_gold == 30)
			return {"passed": ok, "detail": "status=%s extracted_gold=%d stamina_left=%d" % [status, ex_gold, stam]}

		"extracted_exact_45":
			var ok := (status == "extracted" and ex_gold == 45)
			return {"passed": ok, "detail": "status=%s extracted_gold=%d stamina_left=%d" % [status, ex_gold, stam]}

		"extracted_exact_75":
			var ok := (status == "extracted" and ex_gold == 75)
			return {"passed": ok, "detail": "status=%s extracted_gold=%d stamina_left=%d" % [status, ex_gold, stam]}

		"extracted_exact_145":
			var ok := (status == "extracted" and ex_gold == 145)
			return {"passed": ok, "detail": "status=%s extracted_gold=%d stamina_left=%d" % [status, ex_gold, stam]}

	return {"passed": false, "detail": "unknown_check:" + check_name}
