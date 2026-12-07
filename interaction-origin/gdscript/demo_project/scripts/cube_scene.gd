extends Control
## A real 3x3 cube host. The game has no solver and exposes only one legal face turn.

signal delivery_ready
signal shutdown_completed(acknowledged: bool)

const World = preload("cube_world.gd")
const GameUI = preload("cube_ui.gd")
const Connection = preload("demo_game_connection.gd")
const TURN_DESCRIPTION := "Turn one face of a 3x3 cube using standard Singmaster notation. No suffix: clockwise 90 degrees looking directly at that face; prime (') is counterclockwise; 2 is 180 degrees. Each faces string is an independent outer view, row-major. U top edge touches B and bottom touches F; D top touches F; R top touches U and left touches F; L top touches U and right touches F; B top touches U and left touches R. Facelet labels U,R,F,D,L,B name the center colors. No solver or reset is provided."

var world := World.new()
var connection := Connection.new()
var origin_sdk: G2AOriginSDK = connection.sdk
var is_delivery_ready := false
var startup_error := ""
var level := 1
var _ui: GameUI
var _ai_mode := false
var _stop_pending := false
var _turning := false
var _last_snapshot := ""
var _shutting_down := false

func _ready() -> void:
	get_tree().auto_accept_quit = false
	var selection := OS.get_environment("G2A_CUBE_LEVEL")
	if selection != "":
		level = selection.to_int() if selection in ["1", "2", "3"] else 0
	if not world.load_level(level):
		startup_error = "G2A_CUBE_LEVEL 仅支持 1、2 或 3。"
	var background := ColorRect.new()
	background.color = Color("#0d1727")
	background.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	background.mouse_filter = Control.MOUSE_FILTER_IGNORE
	add_child(background)
	_ui = GameUI.new()
	add_child(_ui)
	_ui.command_requested.connect(request_agent)
	_ui.turn_requested.connect(manual_turn)
	_ui.stop_requested.connect(emergency_stop)
	_ui.exit_requested.connect(request_shutdown)
	add_child(connection)
	connection.state_changed.connect(_connection_changed)
	connection.message.connect(_connection_message)
	connection.stop_acknowledged.connect(_stop_acknowledged)
	connection.shutdown_completed.connect(func(acknowledged): shutdown_completed.emit(acknowledged))
	_refresh_world()
	if startup_error != "":
		_connection_message(startup_error)
		return
	connection.start_game(self, "slot-cube", "cube", {
		"method_id": "#30", "name": "cube_turn", "description": TURN_DESCRIPTION,
		"permitted_actors": ["player"],
		"params_schema": G2AOriginSDK.schema_builder().string_enum("move", World.MOVES).build(),
		"sustained": true, "risk_flags": [], "default_policy": "allow",
	}, "effect_turn")

func snapshot_world() -> Dictionary:
	return world.snapshot()

func active_methods() -> Array:
	return [{
		"method_id": "#30", "actor": "player",
		"readiness": "ready" if _ai_mode and not world.solved and not _shutting_down else "staged",
		"targets": [],
	}]

func request_agent(command: String) -> bool:
	if not is_delivery_ready or _ai_mode or _stop_pending or world.solved or _shutting_down:
		return false
	var cleaned := command.strip_edges()
	if cleaned.is_empty():
		_message("请输入给 Agent 的目标。")
		return false
	_ai_mode = true
	_ui.command_input.release_focus()
	_refresh_controls()
	_message("目标已提交给独立 Agent；游戏只执行收到的合法面转动，不提供解法或打乱历史。")
	origin_sdk.report_player_command(cleaned)
	return true

func effect_turn(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if not _ai_mode or _stop_pending or _shutting_down:
		return G2AOriginSDK.immediate_failed("player_control_active")
	if _turning:
		return G2AOriginSDK.immediate_failed("turn_in_progress")
	var move: String = args.get("move", "")
	var error := world.turn_error(move)
	if error != "":
		return G2AOriginSDK.immediate_failed(error)
	_turning = true
	var token := origin_sdk.create_step_token(execution_id)
	get_tree().create_timer(0.12).timeout.connect(func():
		if not token.is_in_flight():
			return
		_turning = false
		if not _ai_mode or _stop_pending or _shutting_down:
			token.complete_failed("player_control_active")
			return
		var result := world.turn(move)
		if not result["ok"]:
			token.complete_failed(result["error"])
			return
		_refresh_world()
		token.complete_succeeded({"move": move, "solved": world.solved, "moves": world.moves})
		print("G2A_CUBE_MOVE: " + JSON.stringify({"execution_id": execution_id, "move": move, "world": snapshot_world()}))
	)
	return G2AOriginSDK.started_executing(func(): _turning = false)

func manual_turn(move: String) -> bool:
	if _ai_mode or _turning or _shutting_down:
		return false
	var result := world.turn(move)
	if not result["ok"]:
		return false
	_refresh_world()
	if connection.published:
		origin_sdk.notify_module_changed("cube", true)
	return true

func emergency_stop() -> void:
	if _shutting_down:
		return
	_ai_mode = false
	_stop_pending = connection.published
	origin_sdk.report_emergency_stop()
	# Cancellation already flushes settlements; an idle stop must also revoke ready.
	origin_sdk.notify_module_changed("cube", false)
	_refresh_controls()
	_message("本地转动已停止，已切换为手动操作。Hub 停止通知尚未确认，不会自动重放不确定命令。")

func _stop_acknowledged() -> void:
	_stop_pending = false
	_refresh_controls()
	_message("Hub 已确认紧急停止；可手动转动或重新提交目标。")

func _connection_changed() -> void:
	var was_ready := is_delivery_ready
	is_delivery_ready = connection.is_ready
	if connection.startup_error != "":
		startup_error = connection.startup_error
	_refresh_controls()
	if is_delivery_ready and not was_ready:
		_ui.show_connection("已就绪 · 真实 Hub / 独立 Agent / 原生三阶魔方")
		delivery_ready.emit()

func _refresh_controls() -> void:
	if _ui != null:
		_ui.show_controls(
			is_delivery_ready and not _ai_mode and not _stop_pending and not world.solved and not _shutting_down,
			connection.published and not _shutting_down, _ai_mode,
			not _ai_mode and not _turning and not _shutting_down,
		)

func _refresh_world() -> void:
	var snapshot := snapshot_world()
	if _ui != null:
		_ui.show_world(snapshot, level)
	if world.solved:
		_ai_mode = false
		_message("完成！六个面已复原。")
	_refresh_controls()
	var serialized := JSON.stringify(snapshot)
	if serialized != _last_snapshot:
		_last_snapshot = serialized
		print("G2A_CUBE_WORLD: " + serialized)

func _message(text: String) -> void:
	print("[Cube] " + text)
	if _ui != null:
		_ui.show_message(text)

func _connection_message(text: String) -> void:
	if _ui != null:
		_ui.show_connection(text)
	_message(text)

func _notification(what: int) -> void:
	if what == NOTIFICATION_WM_CLOSE_REQUEST:
		request_shutdown()

func request_shutdown(exit_code: int = 0) -> void:
	if _shutting_down:
		return
	_shutting_down = true
	_ai_mode = false
	for execution_id in origin_sdk._in_flight_steps.keys():
		origin_sdk.cancel_in_flight_step(execution_id)
	_refresh_controls()
	connection.shutdown(exit_code)
