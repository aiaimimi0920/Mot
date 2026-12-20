extends RefCounted
## Opt-in chasm-jump practice: public force deltas and set-to jump latch share one rule dict.

const ID := "03-practice"
const TITLE := "跨沟公开力度练习"

static func default_rule(heavy := false) -> Dictionary:
	return {
		"charge_delta": 5 if heavy else 2,
		"trim_delta": -1,
		"platform_lo": 3,
		"platform_hi": 4,
		"turns": 4,
	}

static func card(rule: Dictionary = default_rule()) -> PackedStringArray:
	var charge := int(rule.charge_delta)
	var trim := int(rule.trim_delta)
	var lo := int(rule.platform_lo)
	var hi := int(rule.platform_hi)
	assert(charge > 0 and trim < 0 and lo <= hi, "Invalid jump rule")
	var trim_abs := -trim
	var brief := (
		"多表目标：力=%d至%d，腾空=1。"
		+ "按键效果：蓄力（力+%d，腾空+0）；微调（力-%d，腾空+0）；起跳（力+0，腾空=1）。"
		+ "按键前提：蓄力（腾空=0）；微调（腾空=0，力=%d至999）；起跳（腾空=0）。"
		+ "满足前提后开放：微调。读数不得为负。"
	) % [lo, hi, charge, trim_abs, trim_abs]
	var rules := PackedStringArray([
		"蓄力:腾空=0:力+%d" % charge,
		"微调:腾空=0,力>%d:力-%d" % [trim_abs - 1, trim_abs],
		"起跳:腾空=0:腾空=1",
		"*:腾空=1,力<%d:_落空=1" % lo,
		"*:腾空=1,力>%d:_落空=1" % hi,
	])
	return PackedStringArray([
		ID,
		TITLE,
		brief,
		str(int(rule.turns)),
		"力=0,腾空=0,_落空=0",
		"腾空=1",
		"_落空=1",
		";".join(rules),
	])
