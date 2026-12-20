extends SceneTree
## Real controller + shell + SDK queue. The SDK stays outside the tree: no external Hub.

var ctrl: MotVoiceCompanionController
var scratch := OS.get_environment("MOT_VOICE_SCENE_SCRATCH")

func _init() -> void:
	_run.call_deferred()

func _wait_for(check: Callable, label: String) -> bool:
	var deadline := Time.get_ticks_msec() + 6000
	while Time.get_ticks_msec() < deadline:
		if check.call():
			return true
		await process_frame
	push_error("scene input timeout: " + label)
	quit(1)
	return false

func _idle() -> bool:
	return ctrl.online and ctrl.interaction_mode == "dual_active" and not ctrl._cmd_busy and ctrl._cmd_queue.is_empty()

func _run() -> void:
	print("MOT_VOICE_SCENE_START")
	if scratch.is_empty() or DisplayServer.get_name() != "headless" or OS.has_environment("MOT_VOICE_ADMIN_TOKEN") \
			or OS.get_environment("MOT_VOICE_DISABLE_HW_AUDIO") != "1" \
			or not OS.get_environment("MOT_VOICE_URL").begins_with("http://127.0.0.1:"):
		push_error("Use probe_voice_scene.py with its private sidecar")
		quit(2)
		return
	var shell := preload("res://core/testbed_shell.gd").new()
	var sdk := G2AOriginSDK.new()
	sdk.slot_id = "scene-input-fixture"
	sdk.current_epoch = 1
	shell.sdk = sdk
	ctrl = MotVoiceCompanionController.new()
	shell.voice_ctrl = ctrl
	var commits: Array[String] = []
	ctrl.utterance_committed.connect(shell._on_voice_utterance_committed)
	ctrl.utterance_committed.connect(func(text, _mode, _engine, _barged): commits.append(text))
	root.add_child(ctrl)
	if not await _wait_for(func(): return ctrl.online and ctrl.interaction_mode == "off", "initial off"):
		return
	print("MOT_VOICE_SCENE_CONNECTED")
	var epoch := ctrl._controller_epoch
	ctrl.set_interaction_mode("dual_active")
	if not await _wait_for(_idle, "hands-free mode"):
		return
	var armed := FileAccess.open(scratch.path_join("armed"), FileAccess.WRITE)
	if armed == null:
		push_error("cannot signal scene arm: %s" % FileAccess.get_open_error())
		quit(1)
		return
	armed.close()
	if not await _wait_for(func(): return FileAccess.file_exists(scratch.path_join("decoding")), "old upload"):
		return
	shell._advance_sdk_epoch("重置测试场景")
	if not await _wait_for(_idle, "new scene"):
		return
	FileAccess.open(scratch.path_join("canceled"), FileAccess.WRITE).close()
	if not await _wait_for(func(): return commits.has("新指令"), "new final"):
		return
	var commands: Array[String] = []
	for envelope in sdk._outbound_queue:
		if envelope.operation == "origin.player_event" and envelope.payload.kind == "player_command":
			commands.append(envelope.payload.text)
	var valid := sdk.current_epoch == 2 and epoch == ctrl._controller_epoch \
		and commits == ["新指令"] and commands == ["新指令"]
	ctrl.set_interaction_mode("off")
	if not await _wait_for(func(): return ctrl.interaction_mode == "off" and not ctrl._cmd_busy, "off"):
		return
	sdk.free()
	shell.free()
	if not valid:
		push_error("scene input mismatch: commits=%s commands=%s" % [commits, commands])
		quit(1)
		return
	print("MOT_VOICE_SCENE_PASS")
	quit(0)
