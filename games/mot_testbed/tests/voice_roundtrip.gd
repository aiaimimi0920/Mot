extends SceneTree
## Real shell, Origin SDK and voice controller. The harness owns every service.

var commits: Array = []
var accepted: Array = []
var chats: Array = []

func _init() -> void:
	_run.call_deferred()

func _run() -> void:
	var scratch := OS.get_environment("MOT_ROUNDTRIP_DIR")
	var local := RegEx.create_from_string("^http://127\\.0\\.0\\.1:[0-9]+$")
	if scratch.is_empty() or DisplayServer.get_name() != "headless" \
			or OS.get_environment("MOT_VOICE_DISABLE_HW_AUDIO") != "1" \
			or OS.has_environment("MOT_VOICE_ADMIN_TOKEN") or OS.has_environment("MOT_PROVIDER_API_KEY") \
			or local.search(OS.get_environment("MOT_VOICE_URL")) == null \
			or local.search(OS.get_environment("MOT_ORIGIN_URL")) == null:
		push_error("Use probe_voice_roundtrip.py with isolated loopback services")
		quit(2)
		return
	var shell := preload("res://main.tscn").instantiate()
	root.add_child(shell)
	shell.voice_tts_in_automated_tests = true
	shell.voice_ctrl.utterance_committed.connect(func(text, mode, engine, _barge):
		commits.append([text, mode, engine, shell._feedback_label.text]))
	shell.sdk.outbound_accepted.connect(func(operation, _id, payload):
		if operation == "origin.player_event" and payload.get("kind") == "player_command":
			accepted.append(payload["text"]))
	shell.sdk.ai_chat_delivered.connect(func(audience, text): chats.append([audience, text]))
	var deadline := Time.get_ticks_msec() + 40000
	var ready := false
	while Time.get_ticks_msec() < deadline:
		if not ready and shell.hub_connected and shell.voice_ctrl.online:
			if shell.voice_ctrl.interaction_mode != "off":
				push_error("Unexpected initial microphone state")
				quit(1)
				return
			FileAccess.open(scratch.path_join("connected"), FileAccess.WRITE).close()
			ready = true
		if ready and FileAccess.file_exists(scratch.path_join("settled")):
			if shell.voice_ctrl.interaction_mode == "off" and not shell.voice_ctrl.capturing:
				var output := FileAccess.open(scratch.path_join("game.json"), FileAccess.WRITE)
				output.store_string(JSON.stringify({"commits": commits, "accepted": accepted, "chats": chats}))
				output.close()
				quit(0)
				return
		await process_frame
	push_error("Roundtrip timeout: ready=%s commits=%d receipts=%d chats=%d" % [
		ready, commits.size(), accepted.size(), chats.size()])
	quit(1)
