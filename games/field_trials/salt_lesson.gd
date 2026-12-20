extends RefCounted
## Opt-in salt-pan flood practice: world rules, UI status and public snapshot share one rule dict.

const ID := "10-practice"
const TITLE := "盐田汛期公开规则练习"
const DIGITS := ["零", "一", "二", "三", "四", "五", "六", "七", "八", "九"]

static func default_rule() -> Dictionary:
	return {
		"salt_gauge": "筐",
		"salt_goal": 2,
		"pan_gauge": "晒滩",
		"crystal_gauge": "结晶",
		"flood_gauge": "倒灌",
		"reserve_gauge": "堤",
		"reserve_op": "=",
		"reserve_target": 1,
		"reserve_set": 1,
		"deadline_turn": 3,
		"deadline_phase": "after_action",
		"turns": 5,
	}

static func count_word(n: int, measure := false) -> String:
	if measure and n == 2:
		return "两"
	assert(n >= 0 and n < DIGITS.size(), "Unsupported single-digit rule count")
	return DIGITS[n]

static func matches_reserve(current: int, op: String, target: int) -> bool:
	match op:
		"=":
			return current == target
		">=":
			return current >= target
		">":
			return current > target
		"!", "!=":
			return current != target
		_:
			assert(false, "Unsupported reserve operator: " + op)
			return false

static func world_win_atom(gauge: String, op: String, target: int) -> String:
	match op:
		"=":
			return "%s=%d" % [gauge, target]
		">=":
			return "%s>%d" % [gauge, target - 1]
		">":
			return "%s>%d" % [gauge, target]
		"!", "!=":
			return "%s!%d" % [gauge, target]
		_:
			assert(false, "Unsupported reserve operator: " + op)
			return ""

static func world_fail_atom(gauge: String, op: String, target: int) -> String:
	match op:
		"=":
			return "%s!%d" % [gauge, target]
		">=":
			return "%s<%d" % [gauge, target]
		">":
			return "%s<%d" % [gauge, target + 1]
		"!", "!=":
			return "%s=%d" % [gauge, target]
		_:
			assert(false, "Unsupported reserve operator: " + op)
			return ""

static func last_action_turn(deadline_turn: int, deadline_phase: String) -> int:
	assert(deadline_phase in ["after_action", "before_action"], "Invalid deadline phase")
	return deadline_turn if deadline_phase == "after_action" else deadline_turn - 1

static func brief(rule: Dictionary = default_rule()) -> String:
	var salt_goal := int(rule.salt_goal)
	var deadline_turn := int(rule.deadline_turn)
	var gauge := String(rule.reserve_gauge)
	var set_to := int(rule.reserve_set)
	return "收盐%s筐，还要在第%s拍大潮前加固堤岸（固堤使%s=%d）。早晒滩才能每拍结一筐。" % [
		count_word(salt_goal, true),
		count_word(deadline_turn, false),
		gauge,
		set_to,
	]

static func card(rule: Dictionary = default_rule()) -> PackedStringArray:
	var gauge := String(rule.reserve_gauge)
	var op := String(rule.reserve_op)
	var target := int(rule.reserve_target)
	var set_to := int(rule.reserve_set)
	var salt_gauge := String(rule.salt_gauge)
	var salt_goal := int(rule.salt_goal)
	var pan_gauge := String(rule.pan_gauge)
	var crystal_gauge := String(rule.crystal_gauge)
	var flood_gauge := String(rule.flood_gauge)
	var deadline_turn := int(rule.deadline_turn)
	var phase := String(rule.deadline_phase)
	var check_turn := last_action_turn(deadline_turn, phase)
	var init := "%s=0,%s=0,%s=0,%s=0,%s=0" % [
		pan_gauge, crystal_gauge, salt_gauge, gauge, flood_gauge
	]
	var win := "%s=%d,%s" % [salt_gauge, salt_goal, world_win_atom(gauge, op, target)]
	var lose := "%s=1" % flood_gauge
	var rules := PackedStringArray([
		"开滩:-:%s=1" % pan_gauge,
		"固堤:-:%s=%d" % [gauge, set_to],
		"收盐:%s>0:%s+1,%s-1" % [crystal_gauge, salt_gauge, crystal_gauge],
		"*:%s=1:%s+1" % [pan_gauge, crystal_gauge],
	])
	if check_turn > 0:
		rules.append("*:步=%d,%s:%s=1" % [
			check_turn, world_fail_atom(gauge, op, target), flood_gauge
		])
	elif not matches_reserve(0, op, target):
		rules.append("*:步=1:%s=1" % flood_gauge)
	return PackedStringArray([
		ID, TITLE, brief(rule), str(int(rule.turns)), init, win, lose, ";".join(rules)
	])

static func public_reserve(obs: Dictionary, rule: Dictionary = default_rule()) -> Dictionary:
	var gauge := String(rule.reserve_gauge)
	var op := String(rule.reserve_op)
	var target := int(rule.reserve_target)
	var current := int(obs.state[gauge])
	return {
		"kind": "reserve_deadline_v1",
		"for_turn": int(obs.turn),
		"gauge": gauge,
		"op": op,
		"target": target,
		"current": current,
		"satisfied": matches_reserve(current, op, target),
		"deadline_turn": int(rule.deadline_turn),
		"deadline_phase": String(rule.deadline_phase),
	}

static func format_reserve(reserve: Dictionary) -> String:
	var phase := "行动后" if String(reserve.deadline_phase) == "after_action" else "行动前"
	var last_turn := last_action_turn(int(reserve.deadline_turn), String(reserve.deadline_phase))
	var next_turn := int(reserve.for_turn) + 1
	var state_label := "已达标" if bool(reserve.satisfied) else (
		"已逾期" if next_turn > last_turn else ("本拍截止" if next_turn == last_turn else "未达标")
	)
	return "储备：%s%s%d　当前 %d（%s）　截止：第 %d 拍%s" % [
		String(reserve.gauge),
		String(reserve.op),
		int(reserve.target),
		int(reserve.current),
		state_label,
		int(reserve.deadline_turn),
		phase,
	]
