extends SceneTree
## Records public game snapshots, without a Hub connection or access to private rewards.

func _initialize() -> void:
	call_deferred("_capture")

func _capture() -> void:
	var args := OS.get_cmdline_user_args()
	if args.size() != 1 and (args.size() != 2 or args[1] != "long"):
		_fail("Expected one output JSON path and optional long mode")
		return
	var host := Control.new()
	root.add_child(host)
	var golden := _mount(host, "chest_01_golden_hall")
	var silver := _mount(host, "chest_02_silver_crypt")
	if golden == null or silver == null:
		_fail("Cannot mount both chest scenes")
		return

	var golden_rounds: Array[Dictionary] = []
	# Learn each chest once, then alternate the two lower-value ones. Only the
	# middle chest's value will be absent from the last 24 observations.
	for chest in [1, 2, 3]:
		if not _record_open(golden, chest, golden_rounds):
			_fail("Golden room: first discovery failed")
			return
	for i in range(40):
		if not _record_open(golden, 1 if i % 2 == 0 else 3, golden_rounds):
			_fail("Golden room: repeated observation %d failed" % i)
			return

	var silver_rounds: Array[Dictionary] = []
	if not _record_open(silver, 2, silver_rounds):
		_fail("Silver room: discovery failed")
		return
	golden.reset_scene()
	var current := golden.snapshot_world()
	var unopened := silver.snapshot_world()
	if not _all_closed(current) or not _all_closed(unopened):
		_fail("Current projections must hide all amounts")
		return
	var replay := {
		"golden_rounds": golden_rounds,
		"silver_rounds": silver_rounds,
		"current": current,
		"other_room": unopened,
	}
	if args.size() == 2 and not _capture_royal(host, replay):
		return
	var output := FileAccess.open(args[0], FileAccess.WRITE)
	if output == null:
		_fail("Cannot open capture: %s" % error_string(FileAccess.get_open_error()))
		return
	output.store_line(JSON.stringify(replay))
	output.close()
	host.free()
	print("CHEST_MEMORY_CAPTURE golden_rounds=%d silver_rounds=%d" % [golden_rounds.size(), silver_rounds.size()])
	quit(0)

func _capture_royal(host: Control, replay: Dictionary) -> bool:
	var royal := _mount(host, "chest_03_royal_vault")
	if royal == null:
		_fail("Cannot mount the royal vault")
		return false
	var rounds: Array[Dictionary] = []
	for chest in [1, 2, 3]:
		if not _record_open(royal, chest, rounds):
			_fail("Royal vault: first discovery failed")
			return false
	for i in range(129):
		if not _record_open(royal, 2 if i % 2 == 0 else 3, rounds):
			_fail("Royal vault: repeated observation %d failed" % i)
			return false
	royal.reset_scene()
	var current := royal.snapshot_world()
	if not _all_closed(current):
		_fail("Royal vault: reset must hide all amounts")
		return false
	replay["royal_rounds"] = rounds
	replay["royal_room"] = current
	return true

func _mount(host: Control, scene_id: String) -> MotTreasureChestStageBase:
	var packed := load("res://scenes/treasure_chest/%s.tscn" % scene_id) as PackedScene
	if packed == null:
		return null
	var stage := packed.instantiate() as MotTreasureChestStageBase
	host.add_child(stage)
	return stage

func _record_open(stage: MotTreasureChestStageBase, chest: int, rounds: Array[Dictionary]) -> bool:
	var before := stage.snapshot_world()
	if not _all_closed(before) or not stage.human_open_chest(chest):
		return false
	var after := stage.snapshot_world()
	if MotChestNLTestSuite.verify_zero_chest_leak(after) != "" \
			or after["opened_chest_number"] != chest \
			or before["player_coins"] - after["player_coins"] != 1:
		return false
	rounds.append({"before": before, "after": after})
	stage.close_chests_for_next_round()
	return true

func _all_closed(snapshot: Dictionary) -> bool:
	return snapshot["opened_chest_number"] == null \
		and MotChestNLTestSuite.verify_zero_chest_leak(snapshot) == ""

func _fail(message: String) -> void:
	printerr("CHEST_MEMORY_CAPTURE: " + message)
	quit(1)
