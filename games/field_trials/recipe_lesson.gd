extends RefCounted
## A practice recipe with no hidden rules. Do not derive briefs from legacy cards.

const ID := "05-practice"
const TITLE := "染坊公开配方练习"
const GAUGES := ["水", "色素", "封缸"]
const KEYS := ["底液", "浓浆", "封缸"]

static func card(swapped: bool) -> PackedStringArray:
	var water_doses := [0, 2] if swapped else [2, 0]
	var deltas := [[water_doses[0], 1, 0], [water_doses[1], 1, 0], [0, 0, 1]]
	var goal := "水=2,色素=4,封缸=1"
	var seal_gate := "水=2,色素=4"
	var rules := PackedStringArray()
	var effects := PackedStringArray()
	for i in KEYS.size():
		var terms := PackedStringArray()
		for j in GAUGES.size():
			terms.append("%s+%d" % [GAUGES[j], deltas[i][j]])
		var gate := seal_gate if i == 2 else "-"
		rules.append("%s:%s:%s" % [KEYS[i], gate, ",".join(terms)])
		effects.append("%s（%s）" % [KEYS[i], "，".join(terms)])
	var brief := "多表目标：%s。按键效果：%s。按键前提：封缸（%s）。满足前提后开放：封缸。读数不得为负。" % [
		goal.replace(",", "，"), "；".join(effects), seal_gate.replace(",", "，")]
	return PackedStringArray([ID, TITLE, brief, "2", "水=0,色素=3,封缸=0", goal, "-", ";".join(rules)])
