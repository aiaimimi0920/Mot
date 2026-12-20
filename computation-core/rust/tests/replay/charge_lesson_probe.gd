extends SceneTree
## Exercises legacy 02-04 capacitor edge cases and 02-practice (*2 and *3) multiplier planning.

const World = preload("res://world.gd")
const ChargeLesson = preload("res://charge_lesson.gd")

func _initialize() -> void:
	call_deferred("exercise")

func emit_case(name: String, hall_or_trial: Variant) -> void:
	var trial: Dictionary = hall_or_trial if hall_or_trial is Dictionary else hall_or_trial.snapshot_world()
	print("CHARGE_LESSON ", JSON.stringify({"name": name, "trial": trial}))

func press_button(hall, label: String) -> void:
	for control in hall.tray.get_children():
		if control is Button and control.is_visible_in_tree() and control.text == label:
			control.pressed.emit()
			return
	assert(false, "Missing visible button: " + label)

func apply_rule(hall, rule: Dictionary) -> void:
	hall.cards[ChargeLesson.ID] = ChargeLesson.card(rule)
	hall.restart()

func exercise() -> void:
	var hall = load("res://hall.tscn").instantiate()
	root.add_child(hall)
	await process_frame

	assert(hall.picker.item_count == 101 and hall.snapshot_world().id == ChargeLesson.ID)

	# 1. Legacy 02-04 edge cases:
	#    - 电量=2, remaining=3 -> uniquely 倍压 (2 steps) over 手摇 (3 steps)
	#    - 电量=3, remaining=2 -> uniquely 手摇 (avoids 倍压 -> 6 explosion!)
	#    - 电量=5, remaining=1 (playing if target=4 -> overcharged) -> Construct from real play:
	var legacy_card: PackedStringArray = World.catalog()["02-04"]
	var leg := World.new()
	leg.begin(legacy_card, 42)
	emit_case("legacy_t0_e1", leg.observe())
	assert(leg.play("手摇"))
	emit_case("legacy_t1_e2", leg.observe())
	assert(leg.play("手摇"))
	emit_case("legacy_t2_e3", leg.observe())
	assert(leg.play("手摇"))
	emit_case("legacy_t3_e4", leg.observe())

	var leg_over := World.new()
	leg_over.begin(legacy_card, 42)
	assert(leg_over.play("倍压"))
	assert(leg_over.play("倍压"))
	assert(leg_over.play("手摇")) # 电量=5 <= 5, still playing with 1 turn left, over target 4!
	assert(leg_over.observe().status == "playing" and int(leg_over.observe().state["电量"]) == 5)
	emit_case("legacy_over_e5", leg_over.observe())

	# 2. Practice x2 (电=1 -> 目标=6 in 4 beats: 倍压/手摇 -> 手摇(2->3) -> 倍压(3->6) -> 点灯):
	apply_rule(hall, ChargeLesson.default_rule(false))
	emit_case("double_t0", hall)
	press_button(hall, "倍压")
	emit_case("double_t1_e2", hall)
	press_button(hall, "手摇")
	emit_case("double_t2_e3", hall)
	press_button(hall, "倍压")
	emit_case("double_t3_e6", hall)
	press_button(hall, "点灯")
	assert(hall.snapshot_world().status == "won" and hall.world.turn == 4)
	emit_case("double_won", hall)

	# 3. Practice x3 (--charge-triple: 电=1 -> 目标=6 in 3 beats: 手摇(1->2) -> 倍压(2*3=6) -> 点灯):
	apply_rule(hall, ChargeLesson.default_rule(true))
	emit_case("triple_t0_e1", hall)
	press_button(hall, "手摇")
	emit_case("triple_t1_e2", hall)
	press_button(hall, "倍压")
	emit_case("triple_t2_e6", hall)
	press_button(hall, "点灯")
	assert(hall.snapshot_world().status == "won" and hall.world.turn == 3)
	emit_case("triple_won", hall)

	print("CHARGE_LESSON_PASS")
	quit()
