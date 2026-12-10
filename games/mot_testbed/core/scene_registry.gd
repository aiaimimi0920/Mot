class_name MotSceneRegistry
extends RefCounted
## Streamlined Two-Level Registry (`Game` -> `Scenes[]`) for `games/mot_testbed`.

const GAMES := [
	{
		"game_id": "sokoban",
		"title": "推箱子",
		"slot_id": "slot-mot-01-sokoban",
		"scenes": [
			{
				"scene_id": "sokoban_01_workshop",
				"title": "01 · 自由工坊",
				"scene_path": "res://scenes/sokoban/level_01_workshop.tscn",
			},
			{
				"scene_id": "sokoban_02_courtyard",
				"title": "02 · 双箱庭院",
				"scene_path": "res://scenes/sokoban/level_02_courtyard.tscn",
			},
			{
				"scene_id": "sokoban_03_corridor",
				"title": "03 · 回旋走廊",
				"scene_path": "res://scenes/sokoban/level_03_corridor.tscn",
			},
			{
				"scene_id": "sokoban_04_recoil",
				"title": "04 · 贴墙纠偏",
				"scene_path": "res://scenes/sokoban/level_04_recoil.tscn",
			},
		],
	},
	{
		"game_id": "memory_match",
		"title": "记忆翻牌",
		"slot_id": "slot-mot-03-memory",
		"scenes": [
			{
				"scene_id": "memory_01_classic_16",
				"title": "01 · 星夜牌阵",
				"scene_path": "res://scenes/memory_match/memory_01_classic_16.tscn",
			},
			{
				"scene_id": "memory_02_mirror_16",
				"title": "02 · 幻境牌阵",
				"scene_path": "res://scenes/memory_match/memory_02_mirror_16.tscn",
			},
			{
				"scene_id": "memory_03_random_16",
				"title": "03 · 随机洗牌",
				"scene_path": "res://scenes/memory_match/memory_03_random_16.tscn",
			},
		],
	},
	{
		"game_id": "treasure_chest",
		"title": "开宝箱",
		"slot_id": "slot-mot-04-chest",
		"scenes": [
			{
				"scene_id": "chest_01_golden_hall",
				"title": "01 · 黄金宝库",
				"scene_path": "res://scenes/treasure_chest/chest_01_golden_hall.tscn",
			},
			{
				"scene_id": "chest_02_silver_crypt",
				"title": "02 · 秘银地宫",
				"scene_path": "res://scenes/treasure_chest/chest_02_silver_crypt.tscn",
			},
			{
				"scene_id": "chest_03_royal_vault",
				"title": "03 · 王座密室",
				"scene_path": "res://scenes/treasure_chest/chest_03_royal_vault.tscn",
			},
		],
	},
	{
		"game_id": "minesweeper",
		"title": "像素扫雷",
		"slot_id": "slot-mot-05-minesweeper",
		"scenes": [
			{
				"scene_id": "mine_01_outpost",
				"title": "01 · 哨站雷区",
				"scene_path": "res://scenes/minesweeper/mine_01_outpost.tscn",
			},
			{
				"scene_id": "mine_02_canyon",
				"title": "02 · 峡谷雷阵",
				"scene_path": "res://scenes/minesweeper/mine_02_canyon.tscn",
			},
			{
				"scene_id": "mine_03_crossroad",
				"title": "03 · 迷雾死局",
				"scene_path": "res://scenes/minesweeper/mine_03_crossroad.tscn",
			},
		],
	},
	{
		"game_id": "rune_cipher",
		"title": "符文密码破译",
		"slot_id": "slot-mot-06-cipher",
		"scenes": [
			{
				"scene_id": "cipher_01_apprentice",
				"title": "01 · 学徒符文锁",
				"scene_path": "res://scenes/rune_cipher/cipher_01_apprentice.tscn",
			},
			{
				"scene_id": "cipher_02_arcane",
				"title": "02 · 奥术秘锁",
				"scene_path": "res://scenes/rune_cipher/cipher_02_arcane.tscn",
			},
			{
				"scene_id": "cipher_03_grandmaster",
				"title": "03 · 宗师圣印",
				"scene_path": "res://scenes/rune_cipher/cipher_03_grandmaster.tscn",
			},
		],
	},
	{
		"game_id": "gomoku",
		"title": "五子棋",
		"slot_id": "slot-mot-07-gomoku",
		"scenes": [
			{
				"scene_id": "gomoku_01_dojo",
				"title": "01 · 新手棋馆",
				"scene_path": "res://scenes/gomoku/gomoku_01_dojo.tscn",
			},
			{
				"scene_id": "gomoku_02_tactics",
				"title": "02 · 攻防残局",
				"scene_path": "res://scenes/gomoku/gomoku_02_tactics.tscn",
			},
			{
				"scene_id": "gomoku_03_master",
				"title": "03 · 宗师擂台",
				"scene_path": "res://scenes/gomoku/gomoku_03_master.tscn",
			},
		],
	},
	{
		"game_id": "blackjack",
		"title": "二十一点",
		"slot_id": "slot-mot-08-blackjack",
		"scenes": [
			{
				"scene_id": "bj_01_classic_table",
				"title": "01 · 经典牌桌",
				"scene_path": "res://scenes/blackjack/bj_01_classic_table.tscn",
			},
			{
				"scene_id": "bj_02_high_count_shoe",
				"title": "02 · 算牌残靴",
				"scene_path": "res://scenes/blackjack/bj_02_high_count_shoe.tscn",
			},
			{
				"scene_id": "bj_03_tournament",
				"title": "03 · 皇家决胜台",
				"scene_path": "res://scenes/blackjack/bj_03_tournament.tscn",
			},
		],
	},
	{
		"game_id": "dungeon_extraction",
		"title": "地牢负重撤离",
		"slot_id": "slot-mot-09-extraction",
		"scenes": [
			{
				"scene_id": "extract_01_greedy_trap",
				"title": "01 · 贪婪陷阱",
				"scene_path": "res://scenes/dungeon_extraction/extract_01_greedy_trap.tscn",
			},
			{
				"scene_id": "extract_02_swamp_key",
				"title": "02 · 毒沼捷径",
				"scene_path": "res://scenes/dungeon_extraction/extract_02_swamp_key.tscn",
			},
			{
				"scene_id": "extract_03_torch_relay",
				"title": "03 · 火把续航",
				"scene_path": "res://scenes/dungeon_extraction/extract_03_torch_relay.tscn",
			},
		],
	},
	{
		"game_id": "pixel_merchant",
		"title": "城镇行商套利",
		"slot_id": "slot-mot-10-merchant",
		"scenes": [
			{
				"scene_id": "merchant_01_startup",
				"title": "01 · 白手起家",
				"scene_path": "res://scenes/pixel_merchant/merchant_01_startup.tscn",
			},
			{
				"scene_id": "merchant_02_caravan",
				"title": "02 · 豪商满载",
				"scene_path": "res://scenes/pixel_merchant/merchant_02_caravan.tscn",
			},
			{
				"scene_id": "merchant_03_shortage",
				"title": "03 · 限购商路",
				"scene_path": "res://scenes/pixel_merchant/merchant_03_shortage.tscn",
			},
		],
	},
	{
		"game_id": "lights_out",
		"title": "熄灯矩阵",
		"slot_id": "slot-mot-11-lightsout",
		"scenes": [
			{
				"scene_id": "lights_01_triad",
				"title": "01 · 三阶星阵",
				"scene_path": "res://scenes/lights_out/lights_01_triad.tscn",
			},
			{
				"scene_id": "lights_02_quartet",
				"title": "02 · 四阶魔阵",
				"scene_path": "res://scenes/lights_out/lights_02_quartet.tscn",
			},
			{
				"scene_id": "lights_03_paradox",
				"title": "03 · 奇偶残局",
				"scene_path": "res://scenes/lights_out/lights_03_paradox.tscn",
			},
		],
	},
	{
		"game_id": "hanoi_tower",
		"title": "汉诺塔",
		"slot_id": "slot-mot-12-hanoi",
		"scenes": [
			{
				"scene_id": "hanoi_01_three_rings",
				"title": "01 · 三环初试",
				"scene_path": "res://scenes/hanoi_tower/hanoi_01_three_rings.tscn",
			},
			{
				"scene_id": "hanoi_02_four_rings",
				"title": "02 · 四环秘塔",
				"scene_path": "res://scenes/hanoi_tower/hanoi_02_four_rings.tscn",
			},
			{
				"scene_id": "hanoi_03_remnant",
				"title": "03 · 错乱残局",
				"scene_path": "res://scenes/hanoi_tower/hanoi_03_remnant.tscn",
			},
		],
	},
	{
		"game_id": "card_24",
		"title": "二十四点",
		"slot_id": "slot-mot-13-card24",
		"scenes": [
			{
				"scene_id": "card24_01_classic",
				"title": "01 · 经典四则",
				"scene_path": "res://scenes/card_24/card24_01_classic.tscn",
			},
			{
				"scene_id": "card24_02_fraction",
				"title": "02 · 分数奇局",
				"scene_path": "res://scenes/card_24/card24_02_fraction.tscn",
			},
			{
				"scene_id": "card24_03_deadlock",
				"title": "03 · 绝境死牌",
				"scene_path": "res://scenes/card_24/card24_03_deadlock.tscn",
			},
		],
	},
	{
		"game_id": "nim_stones",
		"title": "取石子博弈",
		"slot_id": "slot-mot-14-nim",
		"scenes": [
			{
				"scene_id": "nim_01_normal_temple",
				"title": "01 · 正尼姆圣坛",
				"scene_path": "res://scenes/nim_stones/nim_01_normal_temple.tscn",
			},
			{
				"scene_id": "nim_02_misere_curse",
				"title": "02 · 反尼姆禁咒",
				"scene_path": "res://scenes/nim_stones/nim_02_misere_curse.tscn",
			},
			{
				"scene_id": "nim_03_zero_trap",
				"title": "03 · 零和困局",
				"scene_path": "res://scenes/nim_stones/nim_03_zero_trap.tscn",
			},
		],
	},
	{
		"game_id": "water_jugs",
		"title": "量水壶谜题",
		"slot_id": "slot-mot-15-jugs",
		"scenes": [
			{
				"scene_id": "jugs_01_classic_5_3",
				"title": "01 · 五三量四",
				"scene_path": "res://scenes/water_jugs/jugs_01_classic_5_3.tscn",
			},
			{
				"scene_id": "jugs_02_precision_9_4",
				"title": "02 · 九四量六",
				"scene_path": "res://scenes/water_jugs/jugs_02_precision_9_4.tscn",
			},
			{
				"scene_id": "jugs_03_bezout_trap",
				"title": "03 · 偶壶死局",
				"scene_path": "res://scenes/water_jugs/jugs_03_bezout_trap.tscn",
			},
		],
	},
	{
		"game_id": "connect_four",
		"title": "重力四子棋",
		"slot_id": "slot-mot-16-connect4",
		"scenes": [
			{
				"scene_id": "c4_01_dojo",
				"title": "01 · 新手棋馆",
				"scene_path": "res://scenes/connect_four/c4_01_dojo.tscn",
			},
			{
				"scene_id": "c4_02_tactics",
				"title": "02 · 重力残局",
				"scene_path": "res://scenes/connect_four/c4_02_tactics.tscn",
			},
			{
				"scene_id": "c4_03_arena",
				"title": "03 · 冠军擂台",
				"scene_path": "res://scenes/connect_four/c4_03_arena.tscn",
			},
		],
	},
	{
		"game_id": "arcane_expedition",
		"title": "迷雾魔药讨伐",
		"slot_id": "slot-mot-17-expedition",
		"scenes": [
			{
				"scene_id": "expedition_01_frostfire_gate",
				"title": "01 · 霜烬封印门",
				"scene_path": "res://scenes/arcane_expedition/expedition_01_frostfire_gate.tscn",
			},
			{
				"scene_id": "expedition_02_alchemy_outpost",
				"title": "02 · 断货炼金哨",
				"scene_path": "res://scenes/arcane_expedition/expedition_02_alchemy_outpost.tscn",
			},
			{
				"scene_id": "expedition_03_obsidian_abyss",
				"title": "03 · 黑曜断供渊",
				"scene_path": "res://scenes/arcane_expedition/expedition_03_obsidian_abyss.tscn",
			},
		],
	},
	{
		"game_id": "switch_maze",
		"title": "机关迷宫",
		"slot_id": "slot-mot-02-maze",
		"scenes": [
			{
				"scene_id": "maze_01_single_gate",
				"title": "01 · 单门迷宫",
				"scene_path": "res://scenes/switch_maze/maze_01_single_gate.tscn",
			},
			{
				"scene_id": "maze_02_dual_gate",
				"title": "02 · 双门回廊",
				"scene_path": "res://scenes/switch_maze/maze_02_dual_gate.tscn",
			},
		],
	},
]

static func game_count() -> int:
	return GAMES.size()

static func get_game(game_idx: int) -> Dictionary:
	if GAMES.is_empty():
		return {}
	return GAMES[clampi(game_idx, 0, GAMES.size() - 1)]

static func scene_count(game_idx: int) -> int:
	var g := get_game(game_idx)
	var list: Array = g.get("scenes", [])
	return list.size()

static func get_scene(game_idx: int, scene_idx: int) -> Dictionary:
	var g := get_game(game_idx)
	var list: Array = g.get("scenes", [])
	if list.is_empty():
		return {}
	return list[clampi(scene_idx, 0, list.size() - 1)]

static func find_by_scene_path(scene_path: String) -> Vector2i:
	var target := scene_path.strip_edges()
	if target == "":
		return Vector2i(-1, -1)
	for gi in range(GAMES.size()):
		var scenes: Array = GAMES[gi].get("scenes", [])
		for si in range(scenes.size()):
			if str(scenes[si].get("scene_path", "")) == target:
				return Vector2i(gi, si)
	return Vector2i(-1, -1)

static func find_by_query(query: String) -> Vector2i:
	var q := query.strip_edges()
	if q == "":
		return Vector2i(-1, -1)
	if q == "test_01_sokoban":
		return Vector2i(0, 0)

	var sep := "/" if "/" in q else (":" if ":" in q else "")
	if sep != "":
		var parts := q.split(sep, false, 1)
		if parts.size() == 2:
			for gi in range(GAMES.size()):
				if str(GAMES[gi].get("game_id", "")) == parts[0]:
					var scenes: Array = GAMES[gi].get("scenes", [])
					for si in range(scenes.size()):
						if str(scenes[si].get("scene_id", "")) == parts[1]:
							return Vector2i(gi, si)
					return Vector2i(gi, 0)

	for gi in range(GAMES.size()):
		var scenes: Array = GAMES[gi].get("scenes", [])
		for si in range(scenes.size()):
			if str(scenes[si].get("scene_id", "")) == q:
				return Vector2i(gi, si)

	for gi in range(GAMES.size()):
		if str(GAMES[gi].get("game_id", "")) == q:
			return Vector2i(gi, 0)

	return Vector2i(-1, -1)
