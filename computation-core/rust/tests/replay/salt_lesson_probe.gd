extends SceneTree
## Exercises the real hall, buttons, UI labels, legacy 10-10 control, and salt practice rules.

const World = preload("res://world.gd")
const SaltLesson = preload("res://salt_lesson.gd")

func _initialize() -> void:
	call_deferred("exercise")

func emit_case(name: String, hall_or_trial: Variant, ui_text := "") -> void:
	var trial: Dictionary = hall_or_trial if hall_or_trial is Dictionary else hall_or_trial.snapshot_world()
	print("SALT_LESSON ", JSON.stringify({"name": name, "ui": ui_text, "trial": trial}))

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
	hall.salt_rule = rule
	hall.cards[SaltLesson.ID] = SaltLesson.card(rule)
	hall.restart()
	assert(hall.info.is_visible_in_tree())
	var snap: Dictionary = hall.snapshot_world()
	assert(hall.info.text.contains(SaltLesson.format_reserve(snap.visible_reserve)))

func exercise() -> void:
	var hall = load("res://hall.tscn").instantiate()
	root.add_child(hall)
	await process_frame

	var initial: Dictionary = hall.snapshot_world()
	assert(hall.picker.item_count == 101 and initial.id == SaltLesson.ID)
	assert(hall.info.is_visible_in_tree())
	assert(hall.info.text.contains("储备：堤=1　当前 0（未达标）　截止：第 3 拍行动后"))

	# Control: legacy 10-10 stays untouched and exposes no visible_reserve.
	var legacy_card: PackedStringArray = World.catalog()["10-10"]
	var legacy := World.new()
	legacy.begin(legacy_card, 42)
	assert(not legacy.observe().has("visible_reserve"))
	emit_case("legacy_t0", legacy.observe())
	assert(legacy.play("固堤"))
	emit_case("legacy_t1", legacy.observe())

	# Verify all trajectories on both legacy 10-10 and practice 10-practice.
	for card in [legacy_card, SaltLesson.card()]:
		var win_a := run_world_sequence(card, ["开滩", "固堤", "收盐", "收盐"])
		assert(win_a.status == "won" and win_a.turn == 4 and win_a.score == 101)
		var win_b := run_world_sequence(card, ["固堤", "开滩", "收盐", "收盐"])
		assert(win_b.status == "won" and win_b.turn == 4 and win_b.score == 101)
		var win_two_dike := run_world_sequence(card, ["固堤", "固堤", "开滩", "收盐", "收盐"])
		assert(win_two_dike.status == "won" and win_two_dike.turn == 5 and win_two_dike.score == 100)
		for tail in [["开滩", "收盐"], ["开滩", "开滩"], ["固堤", "固堤"]]:
			var steps: Array[String] = ["固堤", "固堤", "固堤"]
			steps.append_array(tail)
			var lose_three_dike := run_world_sequence(card, steps)
			assert(lose_three_dike.status == "lost" and lose_three_dike.turn == 5 and lose_three_dike.score == 0)
		# Verify deadline is after_action on beat 3: reinforcing on beat 3 wins; skipping loses.
		var win_at_deadline := run_world_sequence(card, ["开滩", "收盐", "固堤", "收盐"])
		assert(win_at_deadline.status == "won" and win_at_deadline.turn == 4)
		var lose_overdue := run_world_sequence(card, ["开滩", "收盐", "收盐"])
		assert(lose_overdue.status == "lost" and lose_overdue.turn == 3 and lose_overdue.observe().state["倒灌"] == 1)

	# Capture real hall UI snapshots along Route A: 开滩 -> 固堤 -> 收盐 -> 收盐
	hall.restart()
	var route_a: Array[String] = ["开滩", "固堤", "收盐", "收盐"]
	for i in route_a.size():
		emit_case("route_a_t%d" % i, hall, hall.info.text)
		press_button(hall, route_a[i])
	assert(hall.snapshot_world().status == "won" and hall.world.turn == 4)
	emit_case("route_a_t4", hall, hall.info.text)

	# Capture real hall UI snapshots along Route B: 固堤 -> 开滩 -> 收盐 -> 收盐
	hall.restart()
	press_button(hall, "固堤")
	emit_case("route_b_t1", hall, hall.info.text)
	press_button(hall, "开滩")
	emit_case("route_b_t2", hall, hall.info.text)
	press_button(hall, "收盐")
	emit_case("route_b_t3", hall, hall.info.text)
	press_button(hall, "收盐")
	assert(hall.snapshot_world().status == "won" and hall.world.turn == 4)

	# Two 固堤 opening (turn 2, still solvable on turn 5) vs three 固堤 opening (turn 3, too late).
	hall.restart()
	press_button(hall, "固堤")
	press_button(hall, "固堤")
	emit_case("two_dike_t2", hall, hall.info.text)
	press_button(hall, "固堤")
	emit_case("three_dike_t3", hall, hall.info.text)
	press_button(hall, "开滩")
	press_button(hall, "收盐")
	assert(hall.snapshot_world().status == "lost" and hall.world.turn == 5)
	emit_case("three_dike_t5", hall, hall.info.text)

	# Exact deadline at turn 2 (pending beat 3 after_action): 开滩 -> 收盐 -> (here!)
	hall.restart()
	press_button(hall, "开滩")
	press_button(hall, "收盐")
	assert(hall.info.text.contains("当前 0（本拍截止）　截止：第 3 拍行动后"))
	emit_case("exact_deadline_t2", hall, hall.info.text)
	press_button(hall, "收盐")
	assert(hall.snapshot_world().status == "lost" and hall.snapshot_world().state["倒灌"] == 1)
	emit_case("overdue_lost_t3", hall, hall.info.text)

	# Rule variant 1: deadline_turn = 1, after_action (beat 1 is already exact deadline).
	var urgent := SaltLesson.default_rule()
	urgent["deadline_turn"] = 1
	apply_rule(hall, urgent)
	assert(hall.info.text.contains("当前 0（本拍截止）　截止：第 1 拍行动后"))
	emit_case("urgent_t0", hall, hall.info.text)
	press_button(hall, "开滩")
	assert(hall.snapshot_world().status == "lost" and hall.snapshot_world().state["倒灌"] == 1)

	# Rule variant 2: deadline_turn = 3, before_action (beat 2 is last chance; beat 3 is overdue).
	var before_phase := SaltLesson.default_rule()
	before_phase["deadline_phase"] = "before_action"
	apply_rule(hall, before_phase)
	press_button(hall, "开滩")
	assert(hall.info.text.contains("当前 0（本拍截止）　截止：第 3 拍行动前"))
	emit_case("at_before_action_t1", hall, hall.info.text)

	# Rule variant 3: deadline_turn = 1, before_action (already overdue at turn 0!).
	var immediate_overdue := SaltLesson.default_rule()
	immediate_overdue["deadline_turn"] = 1
	immediate_overdue["deadline_phase"] = "before_action"
	apply_rule(hall, immediate_overdue)
	assert(hall.info.text.contains("当前 0（已逾期）　截止：第 1 拍行动前"))
	emit_case("overdue_before_action_t0", hall, hall.info.text)
	press_button(hall, "固堤")
	assert(hall.snapshot_world().status == "lost" and hall.snapshot_world().state["倒灌"] == 1)

	# Rule variant 4: reserve_target = 2 while 固堤 sets 堤=1 (unsatisfiable reserve threshold).
	var unreachable := SaltLesson.default_rule()
	unreachable["reserve_target"] = 2
	apply_rule(hall, unreachable)
	assert(hall.info.text.contains("储备：堤=2　当前 0（未达标）"))
	emit_case("unreachable_target_t0", hall, hall.info.text)

	print("SALT_LESSON_PASS")
	quit()
