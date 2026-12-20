extends RefCounted
## Opt-in periodic lamp practice: world rules, UI legend and public snapshot share one rule dict.

const ID := "08-practice"
const TITLE := "巡灯公开图例练习"

static func default_rule(inverted := false, check_phase := "after_action") -> Dictionary:
	var safe_val := 1 if inverted else 0
	var hazard_val := 0 if inverted else 1
	return {
		"gauge": "读灯",
		"hidden_gauge": "_亮",
		"unread_value": -1,
		"period": 2,
		"safe_value": safe_val,
		"hazard_value": hazard_val,
		"sample_choice": "观灯",
		"wait_choice": "巡查",
		"act_choice": "登梯",
		"check_phase": check_phase,
		"turns": 3,
	}

static func brief() -> String:
	return "巡灯的两拍周期中有一拍熄灭。第一拍读到的状态将在第三拍重现；只在熄灭时上梯。"

static func card(rule: Dictionary = default_rule()) -> PackedStringArray:
	var gauge := String(rule.gauge)
	var hidden := String(rule.hidden_gauge)
	var unread := int(rule.unread_value)
	var hazard := int(rule.hazard_value)
	var sample := String(rule.sample_choice)
	var wait := String(rule.wait_choice)
	var act := String(rule.act_choice)
	var phase := String(rule.check_phase)
	assert(phase in ["after_action", "after_toggle"], "Invalid lamp check_phase: " + phase)
	var init := "%s=%d,%s=?,梯=0,灼伤=0" % [gauge, unread, hidden]
	var rules := PackedStringArray([
		"%s:-:%s=%s" % [sample, gauge, hidden],
		"%s:-:%s=%d" % [wait, gauge, unread],
		"%s:-:梯=1" % act,
	])
	var burn := "*:梯=1,%s=%d:灼伤=1" % [hidden, hazard]
	var toggle_a := "*:%s=0:%s=2" % [hidden, hidden]
	var toggle_b := "*:-:%s-1" % hidden
	if phase == "after_action":
		rules.append_array([burn, toggle_a, toggle_b])
	else:
		rules.append_array([toggle_a, toggle_b, burn])
	return PackedStringArray([
		ID, TITLE, brief(), str(int(rule.turns)), init, "梯=1", "灼伤=1", ";".join(rules)
	])

static func public_phase(obs: Dictionary, rule: Dictionary = default_rule()) -> Dictionary:
	var gauge := String(rule.gauge)
	return {
		"kind": "periodic_phase_v1",
		"for_turn": int(obs.turn),
		"gauge": gauge,
		"unread_value": int(rule.unread_value),
		"period": int(rule.period),
		"safe_value": int(rule.safe_value),
		"hazard_value": int(rule.hazard_value),
		"reading": int(obs.state[gauge]),
		"wait_clears_reading": true,
		"sample_choice": String(rule.sample_choice),
		"wait_choice": String(rule.wait_choice),
		"act_choice": String(rule.act_choice),
		"check_phase": String(rule.check_phase),
	}

static func format_phase(vp: Dictionary) -> String:
	var phase_label := (
		"行动后（切换前）" if String(vp.check_phase) == "after_action" else "切换后（拍末）"
	)
	var reading := int(vp.reading)
	var state_text := "未读"
	if reading != int(vp.unread_value):
		state_text = "%d（上拍%s）" % [
			reading,
			"熄灭" if reading == int(vp.safe_value) else "点亮",
		]
	return "相位：%s %d=熄灭、%d=点亮　周期 %d 拍（%s判定）　读数：%s" % [
		String(vp.gauge),
		int(vp.safe_value),
		int(vp.hazard_value),
		int(vp.period),
		phase_label,
		state_text,
	]
