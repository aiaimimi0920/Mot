extends RefCounted
## Opt-in mountain rappel differential-calibration practice: world card, UI legend and snapshot share one rule dict.

const ID := "08-rappel-practice"
const TITLE := "山站差分校表练习"

static func default_rule(minus_bias := false, adjust_delta := 1, max_rope := 3) -> Dictionary:
	return {
		"gauge": "表",
		"unread_value": -1,
		"bias_hidden": "_偏",
		"extra_hidden": "_额外",
		"stage_gauge": "站",
		"base_stage": 0,
		"target_stage": 1,
		"bias_mode": "minus" if minus_bias else "plus",
		"rope_gauge": "绳长",
		"initial_rope": 1,
		"max_rope": max_rope,
		"adjust_choice": "加绳",
		"adjust_delta": adjust_delta,
		"calibrate_choice": "校表",
		"ascend_choice": "登站",
		"descend_choice": "绳降",
		"turns": 5,
	}

static func brief() -> String:
	return "从山站沿绳降到平台。平台距站一或两段；气压表在基站有零或一格偏差。绳长必须匹配落差。"

static func card(rule: Dictionary = default_rule()) -> PackedStringArray:
	var gauge := String(rule.gauge)
	var unread := int(rule.unread_value)
	var bias_h := String(rule.bias_hidden)
	var extra_h := String(rule.extra_hidden)
	var stage_g := String(rule.stage_gauge)
	var base_s := int(rule.base_stage)
	var target_s := int(rule.target_stage)
	var mode := String(rule.bias_mode)
	assert(mode in ["plus", "minus"], "Invalid bias_mode: " + mode)
	var rope_g := String(rule.rope_gauge)
	var init_rope := int(rule.initial_rope)
	var max_rope := int(rule.max_rope)
	var delta := int(rule.adjust_delta)
	var cal_btn := String(rule.calibrate_choice)
	var asc_btn := String(rule.ascend_choice)
	var adj_btn := String(rule.adjust_choice)
	var desc_btn := String(rule.descend_choice)
	var bias_op := "+" if mode == "plus" else "-"
	var init := "%s=%d,%s=?,%s=?,%s=%d,%s=%d,落地=0,跌落=0" % [
		gauge, unread, bias_h, extra_h, stage_g, base_s, rope_g, init_rope
	]
	var rules := PackedStringArray([
		"%s:%s=%d:%s=%s" % [cal_btn, stage_g, base_s, gauge, bias_h],
		"%s:%s=%d:%s=%d,%s=%s,%s%s%s,%s+1" % [
			asc_btn, stage_g, base_s, stage_g, target_s, gauge, extra_h, gauge, bias_op, bias_h, gauge
		],
		"%s:%s=%d,%s<%d:%s+%d" % [adj_btn, stage_g, target_s, rope_g, max_rope, rope_g, delta],
		"%s:%s=%d:落地=1" % [desc_btn, stage_g, target_s],
		"*:落地=1:%s+1" % extra_h,
		"*:落地=1,%s!%s:跌落=1" % [rope_g, extra_h],
	])
	return PackedStringArray([
		ID, TITLE, brief(), str(int(rule.turns)), init, "落地=1", "跌落=1", ";".join(rules)
	])

static func public_calibration(obs: Dictionary, rule: Dictionary = default_rule()) -> Dictionary:
	var gauge := String(rule.gauge)
	var stage_g := String(rule.stage_gauge)
	var rope_g := String(rule.rope_gauge)
	return {
		"kind": "differential_calibration_v1",
		"for_turn": int(obs.turn),
		"gauge": gauge,
		"unread_value": int(rule.unread_value),
		"reading": int(obs.state[gauge]),
		"stage_gauge": stage_g,
		"base_stage": int(rule.base_stage),
		"target_stage": int(rule.target_stage),
		"stage": int(obs.state[stage_g]),
		"bias_mode": String(rule.bias_mode),
		"rope_gauge": rope_g,
		"rope": int(obs.state[rope_g]),
		"adjust_choice": String(rule.adjust_choice),
		"adjust_delta": int(rule.adjust_delta),
		"calibrate_choice": String(rule.calibrate_choice),
		"ascend_choice": String(rule.ascend_choice),
		"descend_choice": String(rule.descend_choice),
	}

static func format_calibration(vc: Dictionary) -> String:
	var op_label := "+" if String(vc.bias_mode) == "plus" else "-"
	var stage_now := int(vc.stage)
	var reading := int(vc.reading)
	var status_label := "基站未校表"
	if stage_now == int(vc.base_stage) and reading != int(vc.unread_value):
		status_label = "基站%s=%d" % [String(vc.gauge), reading]
	elif stage_now == int(vc.target_stage):
		status_label = "山站%s=%d" % [String(vc.gauge), reading]
	return "校准：山站%s = 落差 %s 基站%s　%s：%s+%d　当前：%s" % [
		String(vc.gauge),
		op_label,
		String(vc.gauge),
		String(vc.adjust_choice),
		String(vc.rope_gauge),
		int(vc.adjust_delta),
		status_label,
	]
