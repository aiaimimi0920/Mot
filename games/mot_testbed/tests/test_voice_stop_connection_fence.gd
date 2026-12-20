extends SceneTree
## Offline: nodes are never added to the tree; only feed HTTP completion callbacks.
const Voice = preload("res://core/voice_companion_controller.gd")

func _poll(v: Node, epoch: int) -> void:
	v._on_poll_completed(true,200,JSON.stringify({"ok":true,"controller_epoch":epoch,"latest_seq":1,"vad_valid_after_seq":0,"tts_enabled":false,"tts_speaking":true}).to_utf8_buffer())

func _deliver(v: Node, code: int) -> void:
	v._on_cmd_completed(true,code,'{"ok":true}'.to_utf8_buffer())

func _case(code: int) -> bool:
	var v := Voice.new()
	var events: Array[String] = []
	v.tts_stop_outcome_changed.connect(func(s: String): events.append(s))
	_poll(v, 7)
	v.stop_tts()
	v._cmd_inflight = v._cmd_queue.pop_front()
	v._cmd_busy = true
	_poll(v, 7)
	var ok: bool = events == ["pending"]
	_poll(v, 8)
	v.speak_companion_reply("muted")
	ok = ok and events == ["pending","unknown"] and v._cmd_queue.is_empty()
	_deliver(v, code)
	ok = ok and events == ["pending","unknown"] and v.online and v.tts_speaking and not v.tts_enabled
	v.stop_tts()
	v._cmd_inflight = v._cmd_queue.pop_front()
	_deliver(v, 200)
	ok = ok and events == ["pending","unknown","pending","acknowledged"]
	v.free()
	return ok

func _initialize() -> void:
	var ok := _case(200) and _case(403)
	var v := Voice.new()
	var events: Array[String] = []
	v.tts_stop_outcome_changed.connect(func(s: String): events.append(s))
	_poll(v, 7)
	v.stop_tts()
	_poll(v, 8)
	_poll(v, 9)
	ok = ok and events == ["pending","unknown"] and v._cmd_queue.is_empty()
	v.free()
	print("old OK/reject ignored; queued stop retired once; fresh Stop works: ",ok)
	if not ok: push_error("Stop must not carry over between controller epochs")
	quit(0 if ok else 1)
