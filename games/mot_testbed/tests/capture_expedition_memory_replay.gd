extends SceneTree
## Replays ordinary manual actions and records only the public belt snapshots.

const Stage = preload("res://scenes/arcane_expedition/common/arcane_expedition_stage_base.gd")

func _initialize() -> void:
	call_deferred("_capture")

func _capture() -> void:
	var args := OS.get_cmdline_user_args()
	if args.size() != 1:
		_fail("Expected one output JSON path")
		return
	var scene := "res://scenes/arcane_expedition/expedition_02_alchemy_outpost.tscn"
	var host := Control.new()
	root.add_child(host)
	var stage := (load(scene) as PackedScene).instantiate() as Stage
	host.add_child(stage)
	var frames: Array[Dictionary] = [stage.snapshot_world()]
	var actions: Array[Callable] = [
		stage.human_withdraw.bind("M-06"),
		stage.human_withdraw.bind("M-19"),
		stage.human_brew.bind("R-88"),
		stage.human_drink.bind("pot_starlight"),
		stage.human_advance,
	]
	for action in actions:
		if not action.call():
			_fail("Expedition action failed at frame %d" % frames.size())
			return
		frames.append(stage.snapshot_world())
	if not frames[0]["belt_items"].is_empty() or not frames.back()["belt_items"].is_empty():
		_fail("Existing items must be absent before and after the alchemy sequence")
		return
	stage.reset_scene()
	var reset := stage.snapshot_world()
	var output := FileAccess.open(args[0], FileAccess.WRITE)
	if output == null:
		_fail("Cannot open capture: %s" % error_string(FileAccess.get_open_error()))
		return
	output.store_line(JSON.stringify({"frames": frames, "reset": reset}))
	output.close()
	host.free()
	print("EXPEDITION_MEMORY_CAPTURE public_frames=%d" % frames.size())
	quit(0)

func _fail(message: String) -> void:
	printerr("EXPEDITION_MEMORY_CAPTURE: " + message)
	quit(1)
