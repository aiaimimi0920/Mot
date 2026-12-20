extends SceneTree
## Offline: never add the controller to the tree, so it cannot start HTTP.
const VoiceController = preload("res://core/voice_companion_controller.gd")

func _initialize() -> void:
	var voice := VoiceController.new()
	voice.online = true
	voice.speak_companion_reply("stale speech")
	for i in range(31):
		voice._enqueue_cmd("POST", "/fixture", {"index": i})
	voice.stop_tts()
	var ok: bool = voice._cmd_queue.size() == 32 and voice._cmd_queue[0]["path"] == "/voice/v1/tts/stop"
	voice.request_barge_in()
	ok = ok and voice._cmd_queue.size() == 33 and voice._cmd_queue[1]["path"] == "/voice/v1/barge_in"
	for item in voice._cmd_queue:
		ok = ok and item["path"] != "/voice/v1/tts/speak"
	voice.stop_tts()
	ok = ok and voice._cmd_queue.size() == 33
	voice.toggle_tts()
	ok = ok and not voice.tts_enabled and voice._cmd_queue[2]["path"] == "/voice/v1/mode"
	voice._controller_epoch = 1
	voice.reset_scene_input()
	voice.toggle_tts()
	ok = ok and voice.tts_enabled and voice._cmd_queue.size() == 36
	ok = ok and voice._cmd_queue[0]["path"] == voice.SCENE_RESET
	ok = ok and voice._cmd_queue[3].get("playback_interrupt") == "/voice/v1/mode"
	ok = ok and voice._cmd_queue[4].get("tts_toggle", false)
	ok = ok and JSON.parse_string(voice._cmd_queue[4]["body"]).get("tts_enabled") == true
	voice.free()
	ok = _rapid_ptt_scene_reset() and ok
	if not ok:
		push_error("Playback interruption did not survive saturation in order")
	quit(0 if ok else 1)

func _rapid_ptt_scene_reset() -> bool:
	var voice := VoiceController.new()
	voice.online = true
	voice.interaction_mode = "dual_active"
	voice._controller_epoch = 7
	voice.start_push_to_talk()
	voice.stop_push_to_talk()
	voice.start_push_to_talk()
	voice.stop_push_to_talk()
	var ok: bool = voice._cmd_queue.size() == 4
	voice.reset_scene_input()
	voice.stop_tts()
	voice.toggle_tts()
	voice.toggle_tts()
	voice.start_push_to_talk()
	ok = ok and voice.scene_reset_pending() and not voice.ptt_held and voice._ptt_sessions.is_empty()
	ok = ok and voice._cmd_queue[0]["path"] == voice.SCENE_RESET
	for item in voice._cmd_queue:
		ok = ok and item["path"] not in ["/voice/v1/ptt/start", "/voice/v1/ptt/stop"]
	voice.free()
	return ok
