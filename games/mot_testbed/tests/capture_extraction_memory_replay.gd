extends SceneTree
## Capture ordinary player moves and pickups, without a Hub or private state.

const Stage = preload("res://scenes/dungeon_extraction/common/dungeon_extraction_stage_base.gd")
const SCENE = preload("res://scenes/dungeon_extraction/extract_01_greedy_trap.tscn")

func _initialize() -> void:
	call_deferred("_capture")

func _capture() -> void:
	var args := OS.get_cmdline_user_args()
	if args.size() != 1:
		_fail("Expected one output JSON path")
		return
	var host := Control.new()
	root.add_child(host)
	var stage := SCENE.instantiate() as Stage
	host.add_child(stage)
	var frames: Array[Dictionary] = [stage.snapshot_world()]
	var actions: Array[Callable] = [
		stage.human_move.bind("right"),
		stage.human_move.bind("up"),
		stage.human_pickup,
		stage.human_move.bind("down"),
		stage.human_move.bind("down"),
		stage.human_pickup,
		stage.human_move.bind("up"),
		stage.human_move.bind("left"),
		stage.human_extract,
	]
	for act in actions:
		if not act.call():
			_fail("Player action failed at frame %d" % frames.size())
			return
		frames.append(stage.snapshot_world())
	if frames.back()["game_status"] != "extracted" or int(frames.back()["extracted_gold"]) != 45:
		_fail("Expected the two intended pickups and a 45-gold extraction")
		return
	stage.reset_scene()
	var output := FileAccess.open(args[0], FileAccess.WRITE)
	if output == null:
		_fail("Cannot open capture: %s" % error_string(FileAccess.get_open_error()))
		return
	output.store_line(JSON.stringify({"frames": frames, "reset": stage.snapshot_world()}))
	output.close()
	host.free()
	print("EXTRACTION_MEMORY_CAPTURE public_frames=%d" % frames.size())
	quit(0)

func _fail(message: String) -> void:
	printerr("EXTRACTION_MEMORY_CAPTURE: " + message)
	quit(1)
