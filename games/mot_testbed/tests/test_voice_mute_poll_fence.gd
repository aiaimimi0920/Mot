extends SceneTree
## No transport: nodes remain outside the tree. Feed deterministic HTTP completions.
const Voice = preload("res://core/voice_companion_controller.gd")
func _poll(v: Node, epoch: int, enabled: bool, snapshot: int) -> void:
	v._tts_poll_revision = snapshot
	v._on_poll_completed(true, 200, JSON.stringify({"ok":true,"controller_epoch":epoch,"latest_seq":20,"vad_valid_after_seq":0,"interaction_mode":"off","tts_enabled":enabled}).to_utf8_buffer())
func _ack(v: Node, status: int) -> void:
	v._cmd_inflight = v._cmd_queue.pop_front()
	v._on_cmd_completed(true, status, '{"ok":true}'.to_utf8_buffer())
func _initialize() -> void:
	var v := Voice.new()
	_poll(v, 7, true, 0)
	v.toggle_tts()
	_poll(v, 7, true, 0)
	v.speak_companion_reply("muted fixture speech")
	var ok: bool = not v.tts_enabled and v._cmd_queue.size() == 1
	var before_ack: int = v._tts_preference_revision
	_ack(v, 200)
	_poll(v, 7, true, before_ack)
	ok = ok and not v.tts_enabled
	_poll(v, 7, true, v._tts_preference_revision)
	ok = ok and v.tts_enabled
	v.toggle_tts()
	_ack(v,403)
	ok = ok and not v.online and v._tts_preference_pending == 0
	_poll(v, 7, true, v._tts_preference_revision)
	ok = ok and v.online and v.tts_enabled
	v.toggle_tts()
	_poll(v, 8, true, v._tts_preference_revision)
	ok = ok and v.tts_enabled and v._cmd_queue.is_empty() and v._tts_preference_pending == 0
	print("mute race / post-ack freshness / rejection / reconnect: ", ok)
	v.free()
	if not ok: push_error("TTS preference fence regression")
	quit(0 if ok else 1)
