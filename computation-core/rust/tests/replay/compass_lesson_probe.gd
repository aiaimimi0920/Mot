extends SceneTree
## Exercises real hall UI, legacy 08-05 control, and distorted compass navigation practice.

const World = preload("res://world.gd")
const CompassLesson = preload("res://compass_lesson.gd")

func _initialize() -> void:
	call_deferred("exercise")

func emit_case(name: String, hall_or_trial: Variant, ui_text := "") -> void:
	var trial: Dictionary = hall_or_trial if hall_or_trial is Dictionary else hall_or_trial.snapshot_world()
	print("COMPASS_LESSON ", JSON.stringify({"name": name, "ui": ui_text, "trial": trial}))

func press_button(hall, label: String) -> void:
	for control in hall.tray.get_children():
		if control is Button and control.is_visible_in_tree() and control.text == label:
			control.pressed.emit()
			return
	assert(false, "Missing visible button: " + label)

func find_seed_for(card: PackedStringArray, want_reading: int) -> int:
	for s in range(1, 256):
		var w := World.new()
		w.begin(card, s)
		assert(w.play("校准"))
		if int(w.observe().state["倒向"]) == want_reading:
			return s
	assert(false, "No seed for reading=%d" % want_reading)
	return -1

func apply_rule(hall, rule: Dictionary, run_seed: int) -> void:
	hall.compass_rule = rule
	hall.cards[CompassLesson.ID] = CompassLesson.card(rule)
	hall.number.value = run_seed
	hall.restart()
	assert(hall.info.is_visible_in_tree())
	var snap: Dictionary = hall.snapshot_world()
	assert(hall.info.text.contains(CompassLesson.format_compass(snap.visible_compass)))

func exercise() -> void:
	var hall = load("res://hall.tscn").instantiate()
	root.add_child(hall)
	await process_frame

	var initial: Dictionary = hall.snapshot_world()
	assert(hall.picker.item_count == 101 and initial.id == CompassLesson.ID)

	var std_rule := CompassLesson.default_rule(false)
	var std_card := CompassLesson.card(std_rule)
	var seed_r0 := find_seed_for(std_card, 0)
	var seed_r1 := find_seed_for(std_card, 1)

	# 1. Legacy 08-05 control (no visible_compass): capture t0, t1, and t2 (出发=1, 倒向=-1).
	var legacy_0805: PackedStringArray = World.catalog()["08-05"]
	var leg := World.new()
	leg.begin(legacy_0805, seed_r1)
	assert(not leg.observe().has("visible_compass"))
	emit_case("legacy_0805_t0", leg.observe())
	assert(leg.play("校准"))
	emit_case("legacy_0805_t1", leg.observe())
	assert(leg.play("离台"))
	emit_case("legacy_0805_t2_wiped", leg.observe())

	# 2. Standard polarity (0=normal->循正, 1=reversed->循反), reading=0 -> 校准 -> 离台 -> 循正 -> 循正 wins at turn 4!
	apply_rule(hall, std_rule, seed_r0)
	emit_case("std_r0_t0", hall, hall.info.text)
	press_button(hall, "校准")
	emit_case("std_r0_t1", hall, hall.info.text)
	press_button(hall, "离台")
	emit_case("std_r0_t2", hall, hall.info.text)
	press_button(hall, "循正")
	emit_case("std_r0_t3", hall, hall.info.text)
	press_button(hall, "循正")
	assert(hall.snapshot_world().status == "won" and hall.world.turn == 4)
	emit_case("std_r0_won", hall, hall.info.text)

	# 3. Standard polarity, reading=1 -> 校准 -> 离台 -> 循反 -> 循反 wins at turn 4!
	apply_rule(hall, std_rule, seed_r1)
	press_button(hall, "校准")
	emit_case("std_r1_t1", hall, hall.info.text)
	press_button(hall, "离台")
	emit_case("std_r1_t2", hall, hall.info.text)
	press_button(hall, "循反")
	emit_case("std_r1_t3", hall, hall.info.text)
	press_button(hall, "循反")
	assert(hall.snapshot_world().status == "won" and hall.world.turn == 4)
	emit_case("std_r1_won", hall, hall.info.text)

	# 4. Inverted polarity (--compass-inverted: 0=reversed->循反, 1=normal->循正):
	#    Same reading=0 now requires 循反 x2, whereas reading=1 requires 循正 x2!
	var inv_rule := CompassLesson.default_rule(true)
	apply_rule(hall, inv_rule, seed_r0)
	press_button(hall, "校准")
	emit_case("inv_r0_t1", hall, hall.info.text)
	press_button(hall, "离台")
	emit_case("inv_r0_t2", hall, hall.info.text)
	press_button(hall, "循反")
	emit_case("inv_r0_t3", hall, hall.info.text)
	press_button(hall, "循反")
	assert(hall.snapshot_world().status == "won" and hall.world.turn == 4)

	apply_rule(hall, inv_rule, seed_r1)
	press_button(hall, "校准")
	emit_case("inv_r1_t1", hall, hall.info.text)
	press_button(hall, "离台")
	emit_case("inv_r1_t2", hall, hall.info.text)
	press_button(hall, "循正")
	emit_case("inv_r1_t3", hall, hall.info.text)
	press_button(hall, "循正")
	assert(hall.snapshot_world().status == "won" and hall.world.turn == 4)

	print("COMPASS_LESSON_PASS")
	quit()
