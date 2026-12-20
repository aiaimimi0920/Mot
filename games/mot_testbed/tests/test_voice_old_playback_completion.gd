extends SceneTree
const Voice = preload("res://core/voice_companion_controller.gd")
func poll(v: Node, epoch: int, is_enabled: bool) -> void:
	v._on_poll_completed(true,200,JSON.stringify({"ok":true,"controller_epoch":epoch,"latest_seq":10,"vad_valid_after_seq":0,"tts_enabled":is_enabled}).to_utf8_buffer())
func ack(v: Node, code: int) -> void:
	v._on_cmd_completed(true,code,'{"ok":true}'.to_utf8_buffer())
func _case(route: String, code: int) -> bool:
	var v := Voice.new()
	poll(v, 1, true)
	if route == "barge":
		v.request_barge_in()
	elif route == "speak":
		v.speak_companion_reply("fixture")
	else:
		v.toggle_tts()
	v._cmd_inflight = v._cmd_queue.pop_front()
	v._cmd_busy = true
	poll(v, 2, true)
	v.toggle_tts()
	var current_preference: int = v._tts_preference_pending
	ack(v,code)
	var ok: bool = v.online and v._controller_epoch == 2 and not v.tts_enabled and v._tts_preference_pending == current_preference and current_preference > 0 and v._cmd_queue.size() == 1
	print(route," old ",code," online=",v.online," latest_pending=",v._tts_preference_pending," queue=",v._cmd_queue.size())
	v._cmd_inflight = v._cmd_queue.pop_front()
	ack(v,200)
	ok = ok and v._tts_preference_pending == 0 and not v.tts_enabled
	poll(v, 2, false)
	v.request_barge_in()
	v._cmd_inflight = v._cmd_queue.pop_front()
	ack(v,403)
	ok = ok and not v.online
	v.free()
	return ok
func _initialize() -> void:
	var barge := _case("barge",403)
	var speak := _case("speak",403)
	var preference := _case("preference",403)
	var success := _case("speak",200)
	var v := Voice.new()
	poll(v, 1, true)
	v.speak_companion_reply("queued stale")
	v.request_barge_in()
	poll(v, 2, true)
	var old_queued: int = v._cmd_queue.size()
	print("old playback commands queued after replace=",old_queued)
	v.free()
	var ok: bool = barge and speak and preference and success and old_queued == 0
	if not ok: push_error("Old playback response crossed connection boundary")
	quit(0 if ok else 1)
