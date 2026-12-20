extends RefCounted
## Opt-in distorted compass navigation practice: world card, UI legend and snapshot share one rule dict.

const ID := "08-compass-practice"
const TITLE := "失真罗盘导航练习"

static func default_rule(inverted := false, target_distance := 2, step_delta := 1) -> Dictionary:
	var steps := int((target_distance + step_delta - 1) / step_delta)
	return {
		"gauge": "倒向",
		"unread_value": -1,
		"reversed_hidden": "_反",
		"stage_gauge": "出发",
		"bench_stage": 0,
		"march_stage": 1,
		"progress_gauge": "北距",
		"target_distance": target_distance,
		"step_delta": step_delta,
		"normal_value": 1 if inverted else 0,
		"reversed_value": 0 if inverted else 1,
		"calibrate_choice": "校准",
		"depart_choice": "离台",
		"normal_choice": "循正",
		"reversed_choice": "循反",
		"turns": 2 + steps,
	}

static func brief() -> String:
	return "校准台能看出罗盘是否反向；离台后按罗盘行进两段到北站，向南会下沟。"

static func card(rule: Dictionary = default_rule()) -> PackedStringArray:
	var gauge := String(rule.gauge)
	var unread := int(rule.unread_value)
	var rev_h := String(rule.reversed_hidden)
	var stage_g := String(rule.stage_gauge)
	var bench_st := int(rule.bench_stage)
	var march_st := int(rule.march_stage)
	var prog_g := String(rule.progress_gauge)
	var target_dist := int(rule.target_distance)
	var delta := int(rule.step_delta)
	var norm_val := int(rule.normal_value)
	var rev_val := int(rule.reversed_value)
	var cal_btn := String(rule.calibrate_choice)
	var dep_btn := String(rule.depart_choice)
	var norm_btn := String(rule.normal_choice)
	var rev_btn := String(rule.reversed_choice)
	assert(norm_val != rev_val and bench_st != march_st and target_dist > 0 and delta > 0, "Invalid compass rule")
	var init := "%s=%d,%s=?,%s=%d,%s=0,_指=-1" % [gauge, unread, rev_h, stage_g, bench_st, prog_g]
	var rules := PackedStringArray([
		"%s:%s=%d:%s=%s" % [cal_btn, stage_g, bench_st, gauge, rev_h],
		"%s:%s=%d:%s=%d,%s=%d" % [dep_btn, stage_g, bench_st, stage_g, march_st, gauge, unread],
		"%s:%s=%d:_指=%d" % [norm_btn, stage_g, march_st, norm_val],
		"%s:%s=%d:_指=%d" % [rev_btn, stage_g, march_st, rev_val],
		"*:_指=%s:%s+%d" % [rev_h, prog_g, delta],
		"*:_指>-1,_指!%s:%s-%d" % [rev_h, prog_g, delta],
	])
	return PackedStringArray([
		ID, TITLE, brief(), str(int(rule.turns)), init, "%s=%d" % [prog_g, target_dist], "%s<0" % prog_g, ";".join(rules)
	])

static func public_compass(obs: Dictionary, rule: Dictionary = default_rule()) -> Dictionary:
	var gauge := String(rule.gauge)
	var stage_g := String(rule.stage_gauge)
	var prog_g := String(rule.progress_gauge)
	return {
		"kind": "compass_heading_v1",
		"for_turn": int(obs.turn),
		"gauge": gauge,
		"unread_value": int(rule.unread_value),
		"reading": int(obs.state[gauge]),
		"stage_gauge": stage_g,
		"bench_stage": int(rule.bench_stage),
		"march_stage": int(rule.march_stage),
		"stage": int(obs.state[stage_g]),
		"progress_gauge": prog_g,
		"progress": int(obs.state[prog_g]),
		"target_distance": int(rule.target_distance),
		"step_delta": int(rule.step_delta),
		"normal_value": int(rule.normal_value),
		"reversed_value": int(rule.reversed_value),
		"calibrate_choice": String(rule.calibrate_choice),
		"depart_choice": String(rule.depart_choice),
		"normal_choice": String(rule.normal_choice),
		"reversed_choice": String(rule.reversed_choice),
	}

static func format_compass(vc: Dictionary) -> String:
	var gauge := String(vc.gauge)
	var prog_g := String(vc.progress_gauge)
	var reading := int(vc.reading)
	var stage_now := int(vc.stage)
	var status_label := "%s未校准" % gauge
	if stage_now == int(vc.bench_stage) and reading != int(vc.unread_value):
		status_label = "%s=%d" % [gauge, reading]
	elif stage_now == int(vc.march_stage):
		status_label = "%s=%d/%d" % [prog_g, int(vc.progress), int(vc.target_distance)]
	return "罗盘：%s=%d→%s　%s=%d→%s　目标：%s=%d（每段+%d）　当前：%s" % [
		gauge,
		int(vc.normal_value),
		String(vc.normal_choice),
		gauge,
		int(vc.reversed_value),
		String(vc.reversed_choice),
		prog_g,
		int(vc.target_distance),
		int(vc.step_delta),
		status_label,
	]
