extends SceneTree
## Real production scene, real buttons, real Hub/Core execution. No world injection.

const MAIN_SCENE = preload("res://scenes/main.tscn")
const DemoScene = preload("res://scripts/main_scene.gd")
const TIMEOUT_MS := 180000

var _demo: DemoScene
var _control_path := ""
var _last_control_key := ""
var _chest_requested := false
var _chest_completed := false
var _workshop_requested := false
var _workshop_completed := false
var _finishing := false
var _failed := false

func _initialize() -> void:
	call_deferred("_run")

func _run() -> void:
	_control_path = OS.get_environment("G2A_DELIVERY_CONTROL_FILE")
	if _control_path.is_empty():
		_receipt("failed", {"reason": "G2A_DELIVERY_CONTROL_FILE is required"})
		quit(1)
		return
	_demo = MAIN_SCENE.instantiate()
	root.add_child(_demo)
	_demo.shutdown_completed.connect(_on_shutdown_completed)
	var deadline := Time.get_ticks_msec() + TIMEOUT_MS
	while not _demo.is_delivery_ready:
		if _demo.startup_error != "":
			_fail(_demo.startup_error)
			return
		if Time.get_ticks_msec() >= deadline:
			_fail("Timed out waiting for capabilities, full sync, and online presence ACK")
			return
		await process_frame
	_receipt("ready")
	while not _finishing:
		if Time.get_ticks_msec() >= deadline:
			_fail("Delivery scenario timed out")
			return
		_observe_world()
		if _finishing:
			return
		_poll_control()
		await create_timer(0.05).timeout

func _poll_control() -> void:
	if not FileAccess.file_exists(_control_path):
		return
	var parsed := G2AStrictJson.parse(FileAccess.get_file_as_string(_control_path))
	if not parsed["ok"] or typeof(parsed["data"]) != TYPE_DICTIONARY:
		return
	var control: Dictionary = parsed["data"]
	var phase: String = str(control.get("phase", ""))
	var seq: Variant = control.get("seq", 0)
	if typeof(seq) not in [TYPE_INT, TYPE_FLOAT] or float(seq) < 0 or float(seq) != floor(float(seq)):
		_fail("Control seq must be a nonnegative integer")
		return
	var key := "%s:%s" % [phase, str(seq)]
	if key == _last_control_key:
		return
	if phase not in ["chest", "workshop", "stop"]:
		_fail("Unknown control phase")
		return
	if phase != "stop" and not _demo.is_delivery_ready:
		return
	_last_control_key = key
	if phase == "chest":
		if _chest_requested:
			_fail("Chest command may only be requested once")
			return
		_chest_requested = true
		_demo.get_node("Layout/Actions/ChestCommand").pressed.emit()
		_receipt("chest_requested", {"seq": seq})
	elif phase == "workshop":
		if not _chest_completed or _workshop_completed:
			_fail("Workshop requires completed chest and unfinished workshop")
			return
		_workshop_requested = true
		_demo.get_node("Layout/Actions/WorkshopAlert").pressed.emit()
		_receipt("workshop_requested", {"seq": seq})
	else:
		_finishing = true
		_demo.request_shutdown()

func _observe_world() -> void:
	if _chest_requested and not _chest_completed and _demo.chest_opened:
		if not _demo.at_chest or _demo.gold != 550:
			_fail("Chest effect did not produce at_chest=true and gold=550")
			return
		_chest_completed = true
		_receipt("chest_completed")
	if _workshop_requested and not _workshop_completed and _demo.bench_running:
		if _demo.gold != 510 or _demo.timber != 0 or not _demo.chest_opened:
			_fail("Workshop effect did not produce gold=510, timber=0, bench_running=true")
			return
		_workshop_completed = true
		_receipt("workshop_completed")

func _on_shutdown_completed(acknowledged: bool) -> void:
	_receipt("stopped", {"presence_acknowledged": acknowledged})
	if not acknowledged and not _failed:
		_receipt("failed", {"reason": "Offline presence was not acknowledged"})

func _fail(reason: String) -> void:
	if _finishing:
		return
	_failed = true
	_finishing = true
	_receipt("failed", {"reason": reason})
	_demo.request_shutdown(1)

func _receipt(event: String, details: Dictionary = {}) -> void:
	var receipt := {"event": event}
	receipt.merge(details)
	if is_instance_valid(_demo):
		receipt["world"] = _demo._snapshot_world()
		receipt["epoch"] = _demo.origin_sdk.current_epoch
	print("G2A_DELIVERY_RECEIPT: " + JSON.stringify(receipt))
