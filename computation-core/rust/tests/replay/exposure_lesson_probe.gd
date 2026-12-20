extends SceneTree
## Exercises real hall UI, legacy 08-08 & 08-05 controls, and polarized exposure practice.

const World = preload("res://world.gd")
const ExposureLesson = preload("res://exposure_lesson.gd")

func _initialize() -> void:
	call_deferred("exercise")

func emit_case(name: String, hall_or_trial: Variant, ui_text := "") -> void:
	var trial: Dictionary = hall_or_trial if hall_or_trial is Dictionary else hall_or_trial.snapshot_world()
	print("EXPOSURE_LESSON ", JSON.stringify({"name": name, "ui": ui_text, "trial": trial}))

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
		assert(w.play("试曝"))
		if int(w.observe().state["灰卡"]) == want_reading:
			return s
	assert(false, "No seed for reading=%d" % want_reading)
	return -1

func apply_rule(hall, rule: Dictionary, run_seed: int) -> void:
	hall.exposure_rule = rule
	hall.cards[ExposureLesson.ID] = ExposureLesson.card(rule)
	hall.number.value = run_seed
	hall.restart()
	assert(hall.info.is_visible_in_tree())
	var snap: Dictionary = hall.snapshot_world()
	assert(hall.info.text.contains(ExposureLesson.format_exposure(snap.visible_exposure)))

func exercise() -> void:
	var hall = load("res://hall.tscn").instantiate()
	root.add_child(hall)
	await process_frame

	var initial: Dictionary = hall.snapshot_world()
	assert(hall.picker.item_count == 101 and initial.id == ExposureLesson.ID)

	var std_rule := ExposureLesson.default_rule(false)
	var std_card := ExposureLesson.card(std_rule)
	var seed_r0 := find_seed_for(std_card, 0)
	var seed_r1 := find_seed_for(std_card, 1)

	# 1. Legacy 08-08 control (no visible_exposure): capture t0, t1 (灰卡=1), and t2 (曝光=1, 灰卡=-1).
	var legacy_0808: PackedStringArray = World.catalog()["08-08"]
	var leg := World.new()
	leg.begin(legacy_0808, seed_r1)
	assert(not leg.observe().has("visible_exposure"))
	emit_case("legacy_0808_t0", leg.observe())
	assert(leg.play("试曝"))
	emit_case("legacy_0808_t1", leg.observe())
	assert(leg.play("开快门"))
	emit_case("legacy_0808_t2_wiped", leg.observe())

	# 2. Legacy 08-05 control: capture t0, t1, and t2 (出发=1, 倒向=-1).
	var legacy_0805: PackedStringArray = World.catalog()["08-05"]
	var comp := World.new()
	comp.begin(legacy_0805, seed_r1)
	emit_case("legacy_0805_t0", comp.observe())
	assert(comp.play("校准"))
	emit_case("legacy_0805_t1", comp.observe())
	assert(comp.play("离台"))
	emit_case("legacy_0805_t2_wiped", comp.observe())

	# 3. Standard polarity (0=normal->1 stop, 1=dark->2 stops), reading=0 -> 试曝 -> 开快门 -> 冲洗 wins at turn 3!
	apply_rule(hall, std_rule, seed_r0)
	emit_case("std_r0_t0", hall, hall.info.text)
	press_button(hall, "试曝")
	emit_case("std_r0_t1", hall, hall.info.text)
	press_button(hall, "开快门")
	emit_case("std_r0_t2", hall, hall.info.text)
	press_button(hall, "冲洗")
	assert(hall.snapshot_world().status == "won" and hall.world.turn == 3)
	emit_case("std_r0_won", hall, hall.info.text)

	# 4. Standard polarity, reading=1 (dark->2 stops) -> 试曝 -> 开快门 -> 开快门 -> 冲洗 wins at turn 4!
	apply_rule(hall, std_rule, seed_r1)
	press_button(hall, "试曝")
	emit_case("std_r1_t1", hall, hall.info.text)
	press_button(hall, "开快门")
	emit_case("std_r1_t2", hall, hall.info.text)
	press_button(hall, "开快门")
	emit_case("std_r1_t3", hall, hall.info.text)
	press_button(hall, "冲洗")
	assert(hall.snapshot_world().status == "won" and hall.world.turn == 4)
	emit_case("std_r1_won", hall, hall.info.text)

	# 5. Inverted polarity (--exposure-inverted: 0=dark->2 stops, 1=normal->1 stop):
	#    Same reading=0 now requires 2 stops (开快门 twice), whereas reading=1 wins in 1 stop!
	var inv_rule := ExposureLesson.default_rule(true)
	apply_rule(hall, inv_rule, seed_r0)
	press_button(hall, "试曝")
	emit_case("inv_r0_t1", hall, hall.info.text)
	press_button(hall, "开快门")
	emit_case("inv_r0_t2", hall, hall.info.text)
	press_button(hall, "开快门")
	emit_case("inv_r0_t3", hall, hall.info.text)
	press_button(hall, "冲洗")
	assert(hall.snapshot_world().status == "won" and hall.world.turn == 4)

	apply_rule(hall, inv_rule, seed_r1)
	press_button(hall, "试曝")
	emit_case("inv_r1_t1", hall, hall.info.text)
	press_button(hall, "开快门")
	emit_case("inv_r1_t2", hall, hall.info.text)
	press_button(hall, "冲洗")
	assert(hall.snapshot_world().status == "won" and hall.world.turn == 3)

	print("EXPOSURE_LESSON_PASS")
	quit()
