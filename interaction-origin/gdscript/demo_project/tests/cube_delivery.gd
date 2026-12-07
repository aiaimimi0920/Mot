extends SceneTree
## Production controls only. Observation never turns, resets, or solves the cube.

const Scene = preload("res://scenes/cube.tscn")
const Game = preload("res://scripts/cube_scene.gd")
const GameUI = preload("res://scripts/cube_ui.gd")
# Cover the verifier's 750-second goal wait, up to 120 seconds of in-flight
# model/shutdown settlement, and 30 seconds for startup/player authorization.
# This watchdog must never shorten the Agent's own 600-second goal budget.
const TIMEOUT_MS := 900000

var _game: Game
var _control_path := ""
var _last_control := ""
var _solved_reported := false
var _finishing := false
var _failed := false

func _initialize() -> void:
	call_deferred("_run")

func _run() -> void:
	_game = Scene.instantiate()
	root.add_child(_game)
	_game.shutdown_completed.connect(_shutdown_completed)
	_control_path = OS.get_environment("G2A_CUBE_CONTROL_FILE")
	if _control_path.is_empty():
		_fail("G2A_CUBE_CONTROL_FILE is required")
		return
	var deadline := Time.get_ticks_msec() + TIMEOUT_MS
	while not _game.is_delivery_ready:
		if _game.startup_error != "":
			_fail(_game.startup_error)
			return
		if Time.get_ticks_msec() >= deadline:
			_fail("Timed out waiting for capabilities, full sync, and online presence ACK")
			return
		_poll_control()
		if _finishing:
			return
		await process_frame
	_receipt("ready")
	while not _finishing:
		if Time.get_ticks_msec() >= deadline:
			_fail("Cube delivery timed out")
			return
		if _game.world.solved and not _solved_reported:
			_solved_reported = true
			_receipt("solved")
		_poll_control()
		await create_timer(0.04).timeout

func _poll_control() -> void:
	if not FileAccess.file_exists(_control_path):
		return
	var parsed := G2AStrictJson.parse(FileAccess.get_file_as_string(_control_path))
	if not parsed["ok"] or typeof(parsed["data"]) != TYPE_DICTIONARY:
		return
	var control: Dictionary = parsed["data"]
	var phase: Variant = control.get("phase")
	var seq: Variant = control.get("seq")
	if typeof(seq) not in [TYPE_INT, TYPE_FLOAT] or not is_finite(float(seq)) or float(seq) < 0 or float(seq) != floor(float(seq)):
		_fail("Control seq must be a nonnegative integer")
		return
	var key := "%s:%s" % [str(phase), str(seq)]
	if key == _last_control:
		return
	if phase not in ["solve", "observe", "stop"]:
		_fail("Unknown Cube control phase")
		return
	if phase == "observe":
		_last_control = key
		_receipt("observed", {"seq": seq})
		return
	if phase == "stop":
		_last_control = key
		_finishing = true
		_game.request_shutdown()
		return
	if not _game.is_delivery_ready:
		return
	var button: Button = _game.get_node("Layout/Commands/RequestAgent")
	if button.disabled:
		_fail("Production Agent request button is disabled")
		return
	var command: Variant = control.get("command", GameUI.DEFAULT_COMMAND)
	if typeof(command) != TYPE_STRING or command.strip_edges().is_empty():
		_fail("Control command must be nonempty text")
		return
	var input: LineEdit = _game.get_node("Layout/Commands/CommandInput")
	input.text = command
	_last_control = key
	button.pressed.emit()
	if not _game._ai_mode:
		_fail("Production Agent request was not accepted")
		return
	_receipt("command_sent", {"seq": seq})

func _shutdown_completed(acknowledged: bool) -> void:
	_receipt("stopped", {"presence_acknowledged": acknowledged})
	if not acknowledged and not _failed:
		_receipt("failed", {"reason": "Offline presence was not acknowledged"})

func _fail(reason: String) -> void:
	if _finishing:
		return
	_failed = true
	_finishing = true
	_receipt("failed", {"reason": reason})
	_game.request_shutdown(1)

func _receipt(event: String, details: Dictionary = {}) -> void:
	var receipt := {"event": event, "world": _game.snapshot_world(), "epoch": _game.origin_sdk.current_epoch}
	receipt.merge(details)
	print("G2A_CUBE_RECEIPT: " + JSON.stringify(receipt))
