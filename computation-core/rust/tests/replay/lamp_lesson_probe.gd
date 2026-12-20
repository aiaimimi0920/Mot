extends SceneTree
## Exercises the real hall, legacy 08-10 control, and periodic lamp practice rules.

const World = preload("res://world.gd")
const LampLesson = preload("res://lamp_lesson.gd")

func _initialize() -> void:
	call_deferred("exercise")

func emit_case(name: String, hall_or_trial: Variant, ui_text := "") -> void:
	var trial: Dictionary = hall_or_trial if hall_or_trial is Dictionary else hall_or_trial.snapshot_world()
	print("LAMP_LESSON ", JSON.stringify({"name": name, "ui": ui_text, "trial": trial}))

func press_button(hall, label: String) -> void:
	for control in hall.tray.get_children():
		if control is Button and control.is_visible_in_tree() and control.text == label:
			control.pressed.emit()
			return
	assert(false, "Missing visible button: " + label)

func run_world_sequence(card: PackedStringArray, run_seed: int, actions: Array[String]) -> World:
	var w := World.new()
	w.begin(card, run_seed)
	for step in actions:
		assert(w.play(step), "Illegal action %s at turn %d" % [step, w.turn])
	return w

func find_seed_for_first_reading(card: PackedStringArray, target_reading: int) -> int:
	for s in range(1, 128):
		var w := World.new()
		w.begin(card, s)
		assert(w.play("观灯"))
		if int(w.observe().state["读灯"]) == target_reading:
			return s
	assert(false, "Could not find seed for reading %d" % target_reading)
	return -1

func apply_rule(hall, rule: Dictionary, run_seed: int) -> void:
	hall.lamp_rule = rule
	hall.cards[LampLesson.ID] = LampLesson.card(rule)
	hall.number.value = run_seed
	hall.restart()
	assert(hall.info.is_visible_in_tree())
	var snap: Dictionary = hall.snapshot_world()
	assert(hall.info.text.contains(LampLesson.format_phase(snap.visible_phase)))

func exercise() -> void:
	var hall = load("res://hall.tscn").instantiate()
	root.add_child(hall)
	await process_frame

	var initial: Dictionary = hall.snapshot_world()
	assert(hall.picker.item_count == 101 and initial.id == LampLesson.ID)
	assert(hall.info.text.contains("相位：读灯 0=熄灭、1=点亮　周期 2 拍（行动后（切换前）判定）　读数：未读"))

	var default_card := LampLesson.card()
	var seed_zero := find_seed_for_first_reading(default_card, 0)
	var seed_one := find_seed_for_first_reading(default_card, 1)

	# 1. Legacy 08-10 control stays untouched and has no visible_phase.
	var legacy_card: PackedStringArray = World.catalog()["08-10"]
	var leg0 := World.new()
	leg0.begin(legacy_card, seed_zero)
	assert(not leg0.observe().has("visible_phase"))
	emit_case("legacy_t0", leg0.observe())
	assert(leg0.play("观灯"))
	emit_case("legacy_t1_zero", leg0.observe())
	var leg1 := World.new()
	leg1.begin(legacy_card, seed_one)
	assert(leg1.play("观灯"))
	emit_case("legacy_t1_one", leg1.observe())

	# 2. Verify real World trajectories match between legacy 08-10 and 08-practice.
	for card in [legacy_card, default_card]:
		var win_fast := run_world_sequence(card, seed_one, ["观灯", "登梯"])
		assert(win_fast.status == "won" and win_fast.turn == 2 and win_fast.score == 101)
		var burn_late := run_world_sequence(card, seed_one, ["观灯", "巡查", "登梯"])
		assert(burn_late.status == "lost" and burn_late.observe().state["灼伤"] == 1)

		var win_patrol := run_world_sequence(card, seed_zero, ["观灯", "巡查", "登梯"])
		assert(win_patrol.status == "won" and win_patrol.turn == 3 and win_patrol.score == 100)
		var win_resample := run_world_sequence(card, seed_zero, ["观灯", "观灯", "登梯"])
		assert(win_resample.status == "won" and win_resample.turn == 3 and win_resample.score == 100)
		var burn_early := run_world_sequence(card, seed_zero, ["观灯", "登梯"])
		assert(burn_early.status == "lost" and burn_early.observe().state["灼伤"] == 1)

	# 3. Capture real hall UI snapshots on seed_one (2-beat win: 观灯 -> 登梯).
	apply_rule(hall, LampLesson.default_rule(), seed_one)
	emit_case("fast_t0", hall, hall.info.text)
	press_button(hall, "观灯")
	assert(hall.info.text.contains("读数：1（上拍点亮）"))
	emit_case("fast_t1", hall, hall.info.text)
	press_button(hall, "登梯")
	assert(hall.snapshot_world().status == "won" and hall.world.turn == 2)
	emit_case("fast_t2_won", hall, hall.info.text)

	# 4. Capture real hall UI snapshots on seed_zero via 巡查 (3-beat win: 观灯 -> 巡查 -> 登梯).
	apply_rule(hall, LampLesson.default_rule(), seed_zero)
	emit_case("patrol_t0", hall, hall.info.text)
	press_button(hall, "观灯")
	assert(hall.info.text.contains("读数：0（上拍熄灭）"))
	emit_case("patrol_t1", hall, hall.info.text)
	press_button(hall, "巡查")
	assert(hall.info.text.contains("读数：未读"))
	emit_case("patrol_t2", hall, hall.info.text)
	press_button(hall, "登梯")
	assert(hall.snapshot_world().status == "won" and hall.world.turn == 3)
	emit_case("patrol_t3_won", hall, hall.info.text)

	# 5. Resample path on seed_zero (观灯 -> 观灯 -> 登梯: panel shows 读灯=1 at turn 2).
	apply_rule(hall, LampLesson.default_rule(), seed_zero)
	press_button(hall, "观灯")
	press_button(hall, "观灯")
	assert(int(hall.snapshot_world().state["读灯"]) == 1)
	emit_case("resample_t2", hall, hall.info.text)

	# 6. Polarity-inverted rule (1=熄灭, 0=点亮) on seed_one: 读灯=1 at turn 1 now means beat 1 was safe, so beat 2 is hazard!
	var inv_rule := LampLesson.default_rule(true, "after_action")
	var inv_card := LampLesson.card(inv_rule)
	assert(run_world_sequence(inv_card, seed_one, ["观灯", "登梯"]).status == "lost")
	assert(run_world_sequence(inv_card, seed_one, ["观灯", "巡查", "登梯"]).status == "won")
	apply_rule(hall, inv_rule, seed_one)
	press_button(hall, "观灯")
	assert(hall.info.text.contains("1=熄灭、0=点亮") and hall.info.text.contains("读数：1（上拍熄灭）"))
	emit_case("inverted_t1", hall, hall.info.text)

	# 7. Check-timing variant (after_toggle) on seed_one: toggle runs before burn check, flipping safe beat!
	var toggle_rule := LampLesson.default_rule(false, "after_toggle")
	var toggle_card := LampLesson.card(toggle_rule)
	assert(run_world_sequence(toggle_card, seed_one, ["观灯", "登梯"]).status == "lost")
	assert(run_world_sequence(toggle_card, seed_one, ["观灯", "巡查", "登梯"]).status == "won")
	apply_rule(hall, toggle_rule, seed_one)
	press_button(hall, "观灯")
	assert(hall.info.text.contains("切换后（拍末）判定"))
	emit_case("after_toggle_t1", hall, hall.info.text)

	print("LAMP_LESSON_PASS")
	quit()
