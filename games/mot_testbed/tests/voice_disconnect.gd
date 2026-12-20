extends SceneTree
## Only probe_voice_disconnect.py may terminate this isolated, hardware-disabled client.

func _init() -> void:
	_run.call_deferred()

func _run() -> void:
	var scratch := OS.get_environment("MOT_VOICE_DISCONNECT_DIR")
	if scratch.is_empty() or not OS.get_environment("MOT_VOICE_URL").begins_with("http://127.0.0.1:") \
			or OS.get_environment("MOT_VOICE_DISABLE_HW_AUDIO") != "1" or OS.has_environment("MOT_VOICE_ADMIN_TOKEN"):
		quit(2)
		return
	var ctrl := MotVoiceCompanionController.new()
	root.add_child(ctrl)
	var deadline := Time.get_ticks_msec() + 20000
	var requested := false
	var announced := false
	while Time.get_ticks_msec() < deadline:
		await process_frame
		if not ctrl.online:
			if announced:
				break
			continue
		if not requested:
			if ctrl.interaction_mode != "off":
				break
			requested = true
			ctrl.set_interaction_mode("dual_active")
		elif not announced and ctrl.hands_free_enabled and not ctrl._cmd_busy:
			var marker := FileAccess.open(scratch.path_join("listening"), FileAccess.WRITE)
			marker.close()
			announced = true
		elif announced and not ctrl.hands_free_enabled:
			break
	push_error("controller disconnected, unexpectedly changed mode, or exceeded probe deadline")
	quit(1)
