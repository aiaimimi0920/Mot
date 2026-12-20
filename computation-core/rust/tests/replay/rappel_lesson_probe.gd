extends SceneTree
## Exercises real hall UI, legacy 08-09 control, and differential-calibration rappel practice.

const World = preload("res://world.gd")
const RappelLesson = preload("res://rappel_lesson.gd")

func _initialize() -> void:
	call_deferred("exercise")

func emit_case(name: String, hall_or_trial: Variant, ui_text := "") -> void:
	var trial: Dictionary = hall_or_trial if hall_or_trial is Dictionary else hall_or_trial.snapshot_world()
	print("RAPPEL_LESSON ", JSON.stringify({"name": name, "ui": ui_text, "trial": trial}))

func press_button(hall, label: String) -> void:
	for control in hall.tray.get_children():
		if control is Button and control.is_visible_in_tree() and control.text == label:
			control.pressed.emit()
			return
	assert(false, "Missing visible button: " + label)

func find_seed_for(card: PackedStringArray, want_bias: int, want_station_reading: int) -> int:
	for s in range(1, 256):
		var w := World.new()
		w.begin(card, s)
		assert(w.play("校表"))
		var b := int(w.observe().state["表"])
		assert(w.play("登站"))
		var st := int(w.observe().state["表"])
		if b == want_bias and st == want_station_reading:
			return s
	assert(false, "No seed for bias=%d station=%d" % [want_bias, want_station_reading])
	return -1

func apply_rule(hall, rule: Dictionary, run_seed: int) -> void:
	hall.rappel_rule = rule
	hall.cards[RappelLesson.ID] = RappelLesson.card(rule)
	hall.number.value = run_seed
	hall.restart()
	assert(hall.info.is_visible_in_tree())
	var snap: Dictionary = hall.snapshot_world()
	assert(hall.info.text.contains(RappelLesson.format_calibration(snap.visible_calibration)))

func exercise() -> void:
	var hall = load("res://hall.tscn").instantiate()
	root.add_child(hall)
	await process_frame

	var initial: Dictionary = hall.snapshot_world()
	assert(hall.picker.item_count == 101 and initial.id == RappelLesson.ID)

	var plus_rule := RappelLesson.default_rule(false)
	var plus_card := RappelLesson.card(plus_rule)
	# Case A: bias=1, true_drop=1 -> station_reading=2 (without calibration, 表=2 looks like 2 segments, so 加绳 would lose!).
	var seed_b1_d1 := find_seed_for(plus_card, 1, 2)
	# Case B: bias=1, true_drop=2 -> station_reading=3 (requires 加绳 before 绳降).
	var seed_b1_d2 := find_seed_for(plus_card, 1, 3)

	# 1. Legacy 08-09 control has no visible_calibration; capture turn 0, 1, and 2 (at 站=1).
	var legacy_card: PackedStringArray = World.catalog()["08-09"]
	var leg := World.new()
	leg.begin(legacy_card, seed_b1_d1)
	assert(not leg.observe().has("visible_calibration"))
	emit_case("legacy_t0", leg.observe())
	assert(leg.play("校表"))
	emit_case("legacy_t1", leg.observe())
	assert(leg.play("登站"))
	emit_case("legacy_t2_station", leg.observe())

	# 2. Plus mode, bias=1, true_drop=1 (station 表=2, true_drop=2-1=1 -> immediate 绳降 wins at turn 3!).
	apply_rule(hall, plus_rule, seed_b1_d1)
	emit_case("plus_d1_t0", hall, hall.info.text)
	press_button(hall, "校表")
	emit_case("plus_d1_t1", hall, hall.info.text)
	press_button(hall, "登站")
	emit_case("plus_d1_t2", hall, hall.info.text)
	press_button(hall, "绳降")
	assert(hall.snapshot_world().status == "won" and hall.world.turn == 3)
	emit_case("plus_d1_won", hall, hall.info.text)

	# 3. Plus mode, bias=1, true_drop=2 (station 表=3, true_drop=3-1=2 -> 加绳 then 绳降 wins at turn 4!).
	apply_rule(hall, plus_rule, seed_b1_d2)
	press_button(hall, "校表")
	emit_case("plus_d2_t1", hall, hall.info.text)
	press_button(hall, "登站")
	emit_case("plus_d2_t2", hall, hall.info.text)
	press_button(hall, "加绳")
	emit_case("plus_d2_t3", hall, hall.info.text)
	press_button(hall, "绳降")
	assert(hall.snapshot_world().status == "won" and hall.world.turn == 4)

	# 4. Minus mode (--rappel-minus: 山站表 = 落差 - 基站表), bias=1, true_drop=2 -> station 表=1!
	# Same station 表=1 in minus mode requires 加绳 (true_drop = 1 + 1 = 2)!
	var minus_rule := RappelLesson.default_rule(true)
	var minus_card := RappelLesson.card(minus_rule)
	var seed_minus_b1_d2 := find_seed_for(minus_card, 1, 1)
	apply_rule(hall, minus_rule, seed_minus_b1_d2)
	press_button(hall, "校表")
	emit_case("minus_d2_t1", hall, hall.info.text)
	press_button(hall, "登站")
	emit_case("minus_d2_t2", hall, hall.info.text)
	press_button(hall, "加绳")
	emit_case("minus_d2_t3", hall, hall.info.text)
	press_button(hall, "绳降")
	assert(hall.snapshot_world().status == "won" and hall.world.turn == 4)

	print("RAPPEL_LESSON_PASS")
	quit()
