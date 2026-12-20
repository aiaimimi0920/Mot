extends SceneTree
## Exercises the real hall, legacy 03-07 control, and chasm-jump practice rules.

const World = preload("res://world.gd")
const JumpLesson = preload("res://jump_lesson.gd")

func _initialize() -> void:
	call_deferred("exercise")

func emit_case(name: String, hall_or_trial: Variant) -> void:
	var trial: Dictionary = hall_or_trial if hall_or_trial is Dictionary else hall_or_trial.snapshot_world()
	print("JUMP_LESSON ", JSON.stringify({"name": name, "trial": trial}))

func press_button(hall, label: String) -> void:
	for control in hall.tray.get_children():
		if control is Button and control.is_visible_in_tree() and control.text == label:
			control.pressed.emit()
			return
	assert(false, "Missing visible button: " + label)

func run_world_sequence(card: PackedStringArray, actions: Array[String]) -> World:
	var w := World.new()
	w.begin(card, 42)
	for step in actions:
		assert(w.play(step), "Illegal action %s at turn %d" % [step, w.turn])
	return w

func apply_rule(hall, rule: Dictionary) -> void:
	hall.cards[JumpLesson.ID] = JumpLesson.card(rule)
	hall.restart()
	assert(hall.info.is_visible_in_tree())

func exercise() -> void:
	var hall = load("res://hall.tscn").instantiate()
	root.add_child(hall)
	await process_frame

	var initial: Dictionary = hall.snapshot_world()
	assert(hall.picker.item_count == 101 and initial.id == JumpLesson.ID)

	# 1. Legacy 03-07 control stays untouched.
	var legacy_card: PackedStringArray = World.catalog()["03-07"]
	var leg := World.new()
	leg.begin(legacy_card, 42)
	assert(leg.play("蓄力"))
	emit_case("legacy_t1", leg.observe())

	# 2. Normal rule (+2 charge, -1 trim, platform 3..4): 蓄力 -> 蓄力 -> 起跳 wins; early jump loses.
	var norm_card := JumpLesson.card(JumpLesson.default_rule(false))
	assert(run_world_sequence(norm_card, ["蓄力", "起跳"]).status == "lost")
	assert(run_world_sequence(norm_card, ["蓄力", "蓄力", "起跳"]).status == "won")
	apply_rule(hall, JumpLesson.default_rule(false))
	emit_case("norm_t0", hall)
	press_button(hall, "蓄力")
	emit_case("norm_t1", hall)
	press_button(hall, "蓄力")
	emit_case("norm_t2", hall)
	press_button(hall, "起跳")
	assert(hall.snapshot_world().status == "won" and hall.world.turn == 3)
	emit_case("norm_won", hall)

	# 3. Heavy overshoot rule (+5 charge, -1 trim): 微调 starts locked at 力=0, unlocks at 力=5 -> 微调 -> 起跳 wins!
	var heavy_card := JumpLesson.card(JumpLesson.default_rule(true))
	assert(run_world_sequence(heavy_card, ["蓄力", "起跳"]).status == "lost")
	assert(run_world_sequence(heavy_card, ["蓄力", "微调", "起跳"]).status == "won")
	apply_rule(hall, JumpLesson.default_rule(true))
	assert(not ("微调" in hall.snapshot_world().legal))
	emit_case("heavy_t0", hall)
	press_button(hall, "蓄力")
	assert("微调" in hall.snapshot_world().legal)
	emit_case("heavy_t1", hall)
	press_button(hall, "微调")
	emit_case("heavy_t2", hall)
	press_button(hall, "起跳")
	assert(hall.snapshot_world().status == "won" and hall.world.turn == 3)
	emit_case("heavy_won", hall)

	print("JUMP_LESSON_PASS")
	quit()
