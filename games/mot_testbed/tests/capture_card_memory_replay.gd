extends SceneTree
## Capture what the companion can see during ordinary human flips, never the deck.

const Stage = preload("res://scenes/memory_match/common/memory_match_stage_base.gd")
const Suite = preload("res://scenes/memory_match/tests/memory_nl_test_suite.gd")

func _initialize() -> void:
	call_deferred("_capture")

func _capture() -> void:
	var args := OS.get_cmdline_user_args()
	if args.size() != 1 and (args.size() != 2 or args[1] != "long"):
		_fail("Expected one output JSON path and optional long mode")
		return
	# Accelerate visual animation only during the headless long replay.
	if args.size() == 2:
		Engine.time_scale = 6.0
	var turns := 57 if args.size() == 2 else 21
	var host := Control.new()
	root.add_child(host)
	var stage := (load("res://scenes/memory_match/memory_01_classic_16.tscn") as PackedScene).instantiate() as Stage
	host.add_child(stage)
	var frames: Array[Dictionary] = [stage.snapshot_world()]
	# The older pair teaches positions 1 and 2. Repeat a different mismatch
	# until those positions are outside the recent-observation window.
	for turn in range(turns):
		var first := 1 if turn == 0 else 3
		var second := 2 if turn == 0 else 5
		for card in [first, second]:
			if not stage.human_flip_card(card):
				_fail("Human flip %d failed at turn %d" % [card, turn])
				return
			frames.append(stage.snapshot_world())
		for frame in range(120):
			if not stage.step_busy:
				break
			await process_frame
			await create_timer(0.01).timeout
		if stage.step_busy:
			_fail("Mismatch did not settle")
			return
		frames.append(stage.snapshot_world())
	if not stage.human_flip_card(4):
		_fail("Could not open the reference card")
		return
	frames.append(stage.snapshot_world())
	for snapshot in frames:
		var error := Suite.verify_zero_hidden_leak(snapshot)
		if error != "":
			_fail(error)
			return
	stage.reset_scene()
	var reset := stage.snapshot_world()
	if Suite.verify_zero_hidden_leak(reset) != "" or reset["flippable_hidden_card_numbers"].size() != 16:
		_fail("Reset must hide all 16 cards")
		return
	var output := FileAccess.open(args[0], FileAccess.WRITE)
	if output == null:
		_fail("Cannot open capture: %s" % error_string(FileAccess.get_open_error()))
		return
	output.store_line(JSON.stringify({"frames": frames, "reset": reset}))
	output.close()
	host.free()
	print("CARD_MEMORY_CAPTURE public_frames=%d" % frames.size())
	quit(0)

func _fail(message: String) -> void:
	printerr("CARD_MEMORY_CAPTURE: " + message)
	quit(1)
