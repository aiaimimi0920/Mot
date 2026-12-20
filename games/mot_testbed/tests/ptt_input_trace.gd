extends Node
## Probe-only clocks; the original input handler and transport still run unchanged.

class CommandChannel extends MotVoiceCompanionController.VoiceHttpChannel:
	var stop_started_usec: int
	var stop_send_usec: int
	var stop_send_epoch_ms: float
	var stop_send_return_usec: int
	var stop_reused_connection: bool
	var status_before_stop: int
	var start_reply_ok: bool
	var start_reply_closed: bool
	var stop_same_origin: bool
	var stop_reconnect_status: int
	var stop_last_wait_epoch_ms: float
	var stop_last_wait_usec: int
	var stop_reply_epoch_ms: float
	var stop_reply_usec: int

	func start(endpoint: Array, method: int, path: String, body: String, completion: Callable) -> void:
		if path == "/voice/v1/ptt/stop":
			stop_started_usec = Time.get_ticks_usec()
			stop_send_usec = 0
			status_before_stop = _http.get_status()
			stop_same_origin = _origin == endpoint.slice(0, 3)
			stop_reconnect_status = -1
			stop_last_wait_epoch_ms = 0.0
			stop_last_wait_usec = 0
			stop_reply_epoch_ms = 0.0
			stop_reply_usec = 0
		super.start(endpoint, method, path, body, completion)

	func _advance() -> bool:
		var progressed := super._advance()
		if not progressed and _path == "/voice/v1/ptt/stop" and _request_sent:
			stop_last_wait_epoch_ms = Time.get_unix_time_from_system() * 1000.0
			stop_last_wait_usec = Time.get_ticks_usec()
		return progressed

	func _handle_disconnect() -> void:
		if _path == "/voice/v1/ptt/stop" and not _request_sent:
			stop_reconnect_status = _http.get_status()
		super._handle_disconnect()

	func _finish(success: bool) -> void:
		if _path == "/voice/v1/ptt/start":
			start_reply_ok = success
			start_reply_closed = _close_after_response
		elif _path == "/voice/v1/ptt/stop" and success:
			stop_reply_epoch_ms = Time.get_unix_time_from_system() * 1000.0
			stop_reply_usec = Time.get_ticks_usec()
		super._finish(success)

	func _send() -> void:
		var is_stop := _path == "/voice/v1/ptt/stop"
		if is_stop:
			stop_send_usec = Time.get_ticks_usec()
			stop_send_epoch_ms = Time.get_unix_time_from_system() * 1000.0
			stop_reused_connection = _reused
		super._send()
		if is_stop:
			stop_send_return_usec = Time.get_ticks_usec()

var controller: MotVoiceCompanionController
var command := CommandChannel.new(12000)
var input_usec: int
var previous_command: String
var queued_commands: int
var focus_exits: int

func _input(event: InputEvent) -> void:
	if event is InputEventKey and event.keycode == KEY_V and not event.pressed:
		input_usec = Time.get_ticks_usec()
		previous_command = str(controller._cmd_inflight.get("path", ""))
		queued_commands = controller._cmd_queue.size()

func record_focus_exit() -> void:
	focus_exits += 1

func stop_timings(injected_usec: int) -> Dictionary:
	assert(input_usec >= injected_usec and command.stop_started_usec >= input_usec)
	assert(command.stop_send_usec >= command.stop_started_usec)
	return {
		"inject_to_input_ms": (input_usec - injected_usec) / 1000.0,
		"input_to_command_ms": (command.stop_started_usec - input_usec) / 1000.0,
		"command_to_send_ms": (command.stop_send_usec - command.stop_started_usec) / 1000.0,
		"send_call_ms": (command.stop_send_return_usec - command.stop_send_usec) / 1000.0,
		"send_epoch_ms": command.stop_send_epoch_ms,
		"stop_reused_connection": command.stop_reused_connection,
		"status_before_stop": command.status_before_stop,
		"start_reply_ok": command.start_reply_ok,
		"start_reply_closed": command.start_reply_closed,
		"stop_same_origin": command.stop_same_origin,
		"stop_reconnect_status": command.stop_reconnect_status,
		"previous_command": previous_command,
		"queued_commands": queued_commands,
		"last_wait_epoch_ms": command.stop_last_wait_epoch_ms,
		"reply_epoch_ms": command.stop_reply_epoch_ms,
		"last_wait_to_reply_ms": (command.stop_reply_usec - command.stop_last_wait_usec) / 1000.0
			if command.stop_last_wait_usec > 0 and command.stop_reply_usec > 0 else null,
	}
