extends RefCounted
## Opt-in polarized film exposure practice: world card, UI legend and snapshot share one rule dict.

const ID := "08-exposure-practice"
const TITLE := "偏光底片测光练习"

static func default_rule(inverted := false, normal_stops := 1, dark_stops := 2, max_stops := 2) -> Dictionary:
	return {
		"gauge": "灰卡",
		"unread_value": -1,
		"dark_hidden": "_暗",
		"exposure_gauge": "曝光",
		"normal_value": 1 if inverted else 0,
		"dark_value": 0 if inverted else 1,
		"normal_stops": normal_stops,
		"dark_stops": dark_stops,
		"max_stops": max_stops,
		"shutter_delta": 1,
		"sample_choice": "试曝",
		"shutter_choice": "开快门",
		"develop_choice": "冲洗",
		"turns": 4,
	}

static func brief() -> String:
	return "一次试曝显示底片是否偏暗。正式曝光可选一档或两档，暗片需两档。"

static func card(rule: Dictionary = default_rule()) -> PackedStringArray:
	var gauge := String(rule.gauge)
	var unread := int(rule.unread_value)
	var dark_h := String(rule.dark_hidden)
	var exp_g := String(rule.exposure_gauge)
	var normal_val := int(rule.normal_value)
	var dark_val := int(rule.dark_value)
	var normal_st := int(rule.normal_stops)
	var dark_st := int(rule.dark_stops)
	var max_st := int(rule.max_stops)
	var delta := int(rule.shutter_delta)
	var sample_btn := String(rule.sample_choice)
	var shutter_btn := String(rule.shutter_choice)
	var develop_btn := String(rule.develop_choice)
	assert(normal_val != dark_val and normal_st != dark_st, "Invalid exposure polarity or stops")
	var init := "%s=%d,%s=?,%s=0,冲洗=0,报废=0" % [gauge, unread, dark_h, exp_g]
	var rules := PackedStringArray([
		"%s:%s=0:%s=%s" % [sample_btn, exp_g, gauge, dark_h],
		"%s:%s<%d:%s+%d,%s=%d" % [shutter_btn, exp_g, max_st, exp_g, delta, gauge, unread],
		"%s:%s>0:冲洗=1" % [develop_btn, exp_g],
		"*:冲洗=1,%s=%d,%s!%d:报废=1" % [dark_h, normal_val, exp_g, normal_st],
		"*:冲洗=1,%s=%d,%s!%d:报废=1" % [dark_h, dark_val, exp_g, dark_st],
	])
	return PackedStringArray([
		ID, TITLE, brief(), str(int(rule.turns)), init, "冲洗=1", "报废=1", ";".join(rules)
	])

static func public_exposure(obs: Dictionary, rule: Dictionary = default_rule()) -> Dictionary:
	var gauge := String(rule.gauge)
	var exp_g := String(rule.exposure_gauge)
	return {
		"kind": "exposure_stops_v1",
		"for_turn": int(obs.turn),
		"gauge": gauge,
		"unread_value": int(rule.unread_value),
		"reading": int(obs.state[gauge]),
		"exposure_gauge": exp_g,
		"exposure": int(obs.state[exp_g]),
		"normal_value": int(rule.normal_value),
		"dark_value": int(rule.dark_value),
		"normal_stops": int(rule.normal_stops),
		"dark_stops": int(rule.dark_stops),
		"shutter_delta": int(rule.shutter_delta),
		"sample_choice": String(rule.sample_choice),
		"shutter_choice": String(rule.shutter_choice),
		"develop_choice": String(rule.develop_choice),
	}

static func format_exposure(ve: Dictionary) -> String:
	var gauge := String(ve.gauge)
	var exp_g := String(ve.exposure_gauge)
	var reading := int(ve.reading)
	var exp_now := int(ve.exposure)
	var status_label := "%s未试曝" % gauge
	if reading != int(ve.unread_value):
		status_label = "%s=%d" % [gauge, reading]
	elif exp_now > 0:
		status_label = "%s=%d" % [exp_g, exp_now]
	return "测光：%s=%d→%s%d　%s=%d→%s%d　%s：%s+%d　当前：%s" % [
		gauge,
		int(ve.normal_value),
		exp_g,
		int(ve.normal_stops),
		gauge,
		int(ve.dark_value),
		exp_g,
		int(ve.dark_stops),
		String(ve.shutter_choice),
		exp_g,
		int(ve.shutter_delta),
		status_label,
	]
