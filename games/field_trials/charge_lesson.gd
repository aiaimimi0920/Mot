extends RefCounted
## Opt-in capacitor multiplier practice: shared rule dictionary drives World simulation and brief.

const ID := "02-practice"
const TITLE := "阶梯蓄电公开倍率练习"

static func default_rule(triple := false) -> Dictionary:
	return {
		"factor": 3 if triple else 2,
		"target": 6,
		"max_mul_input": 4,
		"turns": 3 if triple else 4,
	}

static func card(rule: Dictionary = default_rule()) -> PackedStringArray:
	var factor := int(rule.factor)
	var target := int(rule.target)
	var cap := int(rule.max_mul_input)
	var turns := int(rule.turns)
	assert(factor >= 2 and target >= 2 and cap >= 1 and turns >= 2, "Invalid charge rule")
	var mul_ops := PackedStringArray(["_原=电"])
	for _i in range(factor - 1):
		mul_ops.append("电+_原")
	var brief := (
		"多表目标：电=%d，灯=1。"
		+ "按键效果：手摇（电+1，灯+0）；倍压（电*%d，灯+0）；点灯（电+0，灯=1）。"
		+ "按键前提：倍压（电=1至%d）；点灯（电=%d，灯=0）。"
		+ "满足前提后开放：点灯。读数不得为负。"
	) % [target, factor, cap, target]
	var rules := PackedStringArray([
		"手摇:灯=0:电+1",
		"倍压:灯=0,电>0,电<%d:%s" % [cap + 1, ",".join(mul_ops)],
		"点灯:灯=0,电=%d:灯=1" % target,
	])
	return PackedStringArray([
		ID,
		TITLE,
		brief,
		str(turns),
		"电=1,灯=0,_原=0",
		"电=%d,灯=1" % target,
		"-",
		";".join(rules),
	])
