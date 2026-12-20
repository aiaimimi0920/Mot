extends SceneTree
## Launched only by probe_voice_access.py against its ephemeral hardware-disabled sidecar.

var ctrl: MotVoiceCompanionController
var commits: Array[String] = []

func _init() -> void:
	_run.call_deferred()

func _wait_for(check: Callable, label: String) -> bool:
	var deadline := Time.get_ticks_msec() + 6000
	while Time.get_ticks_msec() < deadline:
		if check.call():
			return true
		await process_frame
	push_error("voice access timeout: %s online=%s mode=%s seq=%s held=%s busy=%s pending=%s" % [
		label, ctrl.online, ctrl.interaction_mode, ctrl._latest_seq, ctrl.ptt_held,
		ctrl._cmd_busy, ctrl._ptt_sessions.size()])
	quit(1)
	return false

func _idle() -> bool:
	return not ctrl._cmd_busy and ctrl._cmd_queue.is_empty()

func _run() -> void:
	var scratch := OS.get_environment("MOT_VOICE_ACCESS_SCRATCH")
	if not OS.get_environment("MOT_VOICE_URL").begins_with("http://127.0.0.1:") \
			or OS.get_environment("MOT_VOICE_DISABLE_HW_AUDIO") != "1" or OS.has_environment("MOT_VOICE_ADMIN_TOKEN") \
			or scratch.is_empty():
		push_error("Use probe_voice_access.py with an isolated sidecar")
		quit(2)
		return
	ctrl = MotVoiceCompanionController.new()
	ctrl.utterance_committed.connect(func(text, _mode, _engine, _barged): commits.append(text))
	root.add_child(ctrl)
	if not await _wait_for(func(): return ctrl.online and ctrl.interaction_mode == "off", "initial off"):
		return
	ctrl.set_interaction_mode("push_to_talk_only")
	if not await _wait_for(func(): return _idle() and ctrl.interaction_mode == "push_to_talk_only", "PTT mode"):
		return
	var before := ctrl._latest_seq
	ctrl.start_push_to_talk()
	if not await _wait_for(func(): return _idle() and ctrl.ptt_held and ctrl._latest_seq > before, "PTT start"):
		return
	var old_id := ctrl._held_id
	ctrl.stop_push_to_talk()
	if not await _wait_for(func(): return FileAccess.file_exists(scratch.path_join("decoding")), "decoding"):
		return
	var shell := preload("res://core/testbed_shell.gd").new()
	shell.voice_ctrl = ctrl
	shell.notification(Node.NOTIFICATION_WM_WINDOW_FOCUS_OUT)
	shell.free()
	if not await _wait_for(func(): return _idle() and ctrl.online and ctrl._ptt_sessions.is_empty(), "cancel while finalizing"):
		return
	var marker := FileAccess.open(scratch.path_join("canceled"), FileAccess.WRITE)
	marker.close()
	ctrl.start_push_to_talk()
	ctrl.stop_push_to_talk()
	# Even an already buffered event from the canceled capture cannot be submitted.
	ctrl._dispatch_voice_event({"kind":"asr_final", "text":"旧指令", "capture_id":old_id, "trigger_mode":"push_to_talk"})
	if not await _wait_for(func(): return _idle() and not commits.is_empty(), "fresh release"):
		return
	ctrl.set_interaction_mode("off")
	if not await _wait_for(func(): return _idle() and ctrl.online and ctrl.interaction_mode == "off" and not ctrl.capturing, "cancel and off"):
		return
	if commits != ["新指令"]:
		push_error("canceled PTT committed or duplicate delivery")
		quit(1)
		return
	print("MOT_VOICE_ACCESS_PASS")
	quit(0)
