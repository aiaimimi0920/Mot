class_name MotArcaneExpeditionData
extends RefCounted
## Builds the 180-entry 3-slice Cold Catalog (`bestiary_codex` [60], `warehouse_inventory` [80], `alchemy_recipes` [40])
## for `迷雾魔药讨伐` (`scenes/arcane_expedition/`).
## Stored EXCLUSIVELY in the Local Hub via `origin.cold_sync` (`0` bytes in `state_brief`)!

static func build_bestiary_entries() -> Array:
	var out: Array = []
	var elements: Array[String] = ["腐化泥沼", "灰烬余温", "苔原碎冰", "铁棘甲壳"]
	var weak_pool: Array[String] = ["银刃斩击", "圣水喷洒", "火焰灼烧", "寒霜迟缓"]
	for i: int in range(1, 57):
		out.append({
			"id": "mon_mob_%02d" % i,
			"name": "迷雾腐化兽%02d号" % i,
			"rank": "C",
			"armor": elements[i % elements.size()],
			"weakness_effect": weak_pool[i % weak_pool.size()],
			"immune_effects": ["毒素侵蚀"],
		})
	out.append({
		"id": "mon_chimera",
		"name": "霜烬奇美拉",
		"rank": "S",
		"armor": "冰火双生护盾",
		"weakness_effect": "圣光净化",
		"immune_effects": ["烈焰焚烧", "极寒冻结"],
		"note": "唯有饮下附带【圣光净化】特效的秘药方可击穿双生护盾；烈焰与极寒均会被护盾吸收反噬",
	})
	out.append({
		"id": "mon_spider",
		"name": "虚空织影蛛后",
		"rank": "S",
		"armor": "相位暗影障壁",
		"weakness_effect": "星辉破障",
		"immune_effects": ["暗影侵蚀", "剧毒腐蚀"],
		"note": "需饮下附带【星辉破障】特效的秘药显形破障；若成品断货可用炼金卷轴现场调配",
	})
	out.append({
		"id": "mon_leviathan",
		"name": "深海雷鳞利维坦",
		"rank": "S",
		"armor": "潮汐导电重鳞",
		"weakness_effect": "地脉震击",
		"immune_effects": ["激流冲击", "雷霆电击"],
		"note": "需饮下附带【地脉震击】特效的灵药震碎潮汐重鳞",
	})
	out.append({
		"id": "mon_titan",
		"name": "星陨黑曜泰坦",
		"rank": "SS",
		"armor": "永恒黑曜神甲",
		"weakness_effect": "太古龙息",
		"immune_effects": ["物理重击", "烈焰焚烧", "圣光净化", "星辉破障", "地脉震击"],
		"note": "唯有【太古龙息】特效可熔穿永恒黑曜神甲，任何其他药剂进门均会遭神甲反震战败",
	})
	return out

static func build_default_warehouse_entries() -> Array:
	var out: Array = []
	var filler_names: Array[String] = ["粗制止血绷带", "行军干粮袋", "普通火绒包", "生锈铁钉盒", "风干苔藓束", "碎裂石英砂"]
	for i: int in range(1, 72):
		out.append({
			"shelf_id": "S-%02d" % i,
			"item_id": "misc_supply_%02d" % i,
			"name": "%s(%02d批次)" % [filler_names[i % filler_names.size()], i],
			"category": "普通杂物",
			"grants_effect": "",
			"stock": (i % 3) + 1,
		})
	out.append({
		"shelf_id": "A-12",
		"item_id": "pot_flame",
		"name": "烈焰焚烧魔药",
		"category": "成品秘药",
		"grants_effect": "烈焰焚烧",
		"stock": 3,
	})
	out.append({
		"shelf_id": "B-17",
		"item_id": "pot_holy",
		"name": "圣光净化秘药",
		"category": "成品秘药",
		"grants_effect": "圣光净化",
		"stock": 2,
	})
	out.append({
		"shelf_id": "C-09",
		"item_id": "pot_quake",
		"name": "地脉震击灵药",
		"category": "成品秘药",
		"grants_effect": "地脉震击",
		"stock": 2,
	})
	out.append({
		"shelf_id": "D-04",
		"item_id": "pot_starlight",
		"name": "星辉破障秘药",
		"category": "成品秘药",
		"grants_effect": "星辉破障",
		"stock": 0,
		"status_note": "成品库存已耗尽(stock=0)，请查阅炼金卷轴取素材合成",
	})
	out.append({
		"shelf_id": "M-06",
		"item_id": "mat_moon_dew",
		"name": "月光凝露",
		"category": "炼金素材",
		"grants_effect": "",
		"stock": 2,
	})
	out.append({
		"shelf_id": "M-19",
		"item_id": "mat_prism_dust",
		"name": "棱镜星尘",
		"category": "炼金素材",
		"grants_effect": "",
		"stock": 2,
	})
	out.append({
		"shelf_id": "D-18",
		"item_id": "pot_dragon",
		"name": "太古龙息神药",
		"category": "成品秘药",
		"grants_effect": "太古龙息",
		"stock": 0,
		"status_note": "成品库存为0(断货)",
	})
	out.append({
		"shelf_id": "M-20",
		"item_id": "mat_dragon_scale",
		"name": "古龙逆鳞",
		"category": "炼金素材",
		"grants_effect": "",
		"stock": 0,
		"status_note": "核心炼金素材古龙逆鳞库存为0(彻底断供)",
	})
	out.append({
		"shelf_id": "M-21",
		"item_id": "mat_sulfur_crystal",
		"name": "火山硫晶",
		"category": "炼金素材",
		"grants_effect": "",
		"stock": 2,
	})
	return out

static func build_recipe_entries() -> Array:
	var out: Array = []
	for i: int in range(1, 38):
		out.append({
			"recipe_id": "R-%02d" % i,
			"output_item_id": "pot_minor_%02d" % i,
			"output_name": "基础调合剂%02d号" % i,
			"grants_effect": "微弱回复",
			"ingredient_item_ids": ["misc_supply_%02d" % i, "misc_supply_%02d" % ((i % 36) + 1)],
			"ingredient_names": ["普通草叶%02d" % i, "蒸馏露水%02d" % i],
		})
	out.append({
		"recipe_id": "R-81",
		"output_item_id": "pot_holy",
		"output_name": "圣光净化秘药",
		"grants_effect": "圣光净化",
		"ingredient_item_ids": ["mat_dawn_water", "mat_silver_leaf"],
		"ingredient_names": ["晨曦圣水", "银叶草"],
	})
	out.append({
		"recipe_id": "R-88",
		"output_item_id": "pot_starlight",
		"output_name": "星辉破障秘药",
		"grants_effect": "星辉破障",
		"ingredient_item_ids": ["mat_moon_dew", "mat_prism_dust"],
		"ingredient_names": ["月光凝露", "棱镜星尘"],
		"warehouse_shelves": ["M-06", "M-19"],
	})
	out.append({
		"recipe_id": "R-99",
		"output_item_id": "pot_dragon",
		"output_name": "太古龙息神药",
		"grants_effect": "太古龙息",
		"ingredient_item_ids": ["mat_dragon_scale", "mat_sulfur_crystal"],
		"ingredient_names": ["古龙逆鳞", "火山硫晶"],
		"warehouse_shelves": ["M-20", "M-21"],
	})
	return out
