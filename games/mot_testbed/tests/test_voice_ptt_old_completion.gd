extends SceneTree
## Offline: never attach the controller; feed deterministic HTTP completion callbacks.
const Voice = preload("res://core/voice_companion_controller.gd")
func _poll(v: Node, epoch: int) -> void:
	v._on_poll_completed(true, 200, JSON.stringify({"ok":true,"controller_epoch":epoch,"latest_seq":1,"vad_valid_after_seq":0,"interaction_mode":"dual_active"}).to_utf8_buffer())
func _send_next(v: Node) -> void:
	v._cmd_inflight = v._cmd_queue.pop_front()
	v._cmd_busy = true
func _reply(v: Node, code: int) -> void:
	v._on_cmd_completed(true, code, '{"ok":true}'.to_utf8_buffer())
func _old_start(code: int, same_number: bool) -> bool:
	var v := Voice.new()
	_poll(v, 1)
	v.start_push_to_talk()
	_send_next(v)
	var old_id: String = v._held_id
	if same_number:
		v._on_poll_completed(false, 0, PackedByteArray())
	_poll(v, 1 if same_number else 2)
	v.start_push_to_talk()
	var fresh_id: String = v._held_id
	_reply(v, code)
	var ok: bool = v.online and v.ptt_held and fresh_id != old_id and v._ptt_sessions.has(fresh_id)
	ok = ok and v._cmd_queue.size() == 2 and v._cmd_queue[0].get("capture_id") == old_id and v._cmd_queue[0].get("path") == "/voice/v1/ptt/cancel"
	ok = ok and v._cmd_queue[1].get("capture_id") == fresh_id and v._cmd_queue[1].get("path") == "/voice/v1/ptt/start"
	v.free()
	return ok
func _current_rejection() -> bool:
	var v := Voice.new()
	_poll(v, 1)
	v.start_push_to_talk()
	var capture_id: String = v._held_id
	_send_next(v)
	_reply(v, 403)
	var ok: bool = not v.online and not v.ptt_held and v._cmd_queue.size() == 1 and v._cmd_queue[0].get("capture_id") == capture_id
	v.free()
	return ok
func _initialize() -> void:
	var stale_ack := _old_start(200, false)
	var stale_reject := _old_start(403, false)
	var same_number_reject := _old_start(403, true)
	var current_reject := _current_rejection()
	print("old 200=",stale_ack," old 403=",stale_reject," same-number reconnect=",same_number_reject," current 403=",current_reject)
	var ok := stale_ack and stale_reject and same_number_reject and current_reject
	if not ok: push_error("PTT completion ownership regression")
	quit(0 if ok else 1)
