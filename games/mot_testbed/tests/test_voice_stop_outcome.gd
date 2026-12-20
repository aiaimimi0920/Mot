extends SceneTree
## Offline: controller is never added to the tree, so HTTP cannot start.
const Controller = preload("res://core/voice_companion_controller.gd")

func _complete(voice: Node, success: bool, code: int, text: String) -> void:
	voice._cmd_inflight = voice._cmd_queue.pop_front()
	voice._on_cmd_completed(success, code, text.to_utf8_buffer())

func _initialize() -> void:
	var v := Controller.new()
	var found: Array[String] = []
	v.tts_stop_outcome_changed.connect(func(s: String): found.append(s))
	v.online = true
	v.tts_enabled = false
	v.stop_tts()
	_complete(v, true, 200, '{"ok":true}')
	v.tts_speaking = true
	v.stop_tts()
	_complete(v, true, 403, '{"ok":false}')
	v.stop_tts()
	var ok: bool = found == ["pending", "acknowledged", "pending", "rejected", "unknown"]
	ok = ok and not v.tts_speaking and v._cmd_queue.is_empty()
	v.online = true
	v.stop_tts()
	_complete(v, false, 0, "")
	ok = ok and found[-1] == "unknown" and v._cmd_queue.is_empty()
	v.online = true
	v.stop_tts()
	v._cmd_inflight = v._cmd_queue.pop_front()
	v.stop_tts()
	var before := found.size()
	v._on_cmd_completed(true, 200, '{"ok":true}'.to_utf8_buffer())
	ok = ok and found.size() == before and v._cmd_queue.size() == 1
	_complete(v, true, 200, '{"ok":true}')
	ok = ok and found[-1] == "acknowledged"
	v.stop_tts()
	v._mark_offline()
	ok = ok and found[-1] == "unknown" and v._cmd_queue.is_empty()
	v.free()
	if not ok:
		push_error("Unexpected explicit Stop outcomes: " + str(found))
	quit(0 if ok else 1)
