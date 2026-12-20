extends RefCounted
## A delayed controller poll and a scene-reset reply use independent sockets.

static func _poll(ctrl: MotVoiceCompanionController, seq: int, events: Array, epoch: int = 1) -> void:
	var data := {"ok":true, "controller_epoch":epoch, "interaction_mode":"dual_active",
		"latest_seq":seq, "vad_valid_after_seq":0, "events":events}
	ctrl._on_poll_completed(true, 200, JSON.stringify(data).to_utf8_buffer())

static func _final(seq: int, text: String) -> Dictionary:
	return {"seq":seq, "kind":"asr_final", "text":text, "trigger_mode":"hands_free_vad"}

static func _ack(ctrl: MotVoiceCompanionController, data: Dictionary) -> void:
	ctrl._on_cmd_completed(true, 200, JSON.stringify(data).to_utf8_buffer())

static func verify(check: Callable) -> void:
	var ctrl := MotVoiceCompanionController.new()
	var delivered: Array = []
	ctrl.utterance_committed.connect(func(text, _mode, _engine, _barged): delivered.append(text))
	ctrl.partial_subtitle_changed.connect(func(text, _mode): delivered.append(text))
	ctrl.barge_in_triggered.connect(func(reason): delivered.append(reason))
	_poll(ctrl, 1, [])
	for i in range(32):
		ctrl.speak_companion_reply("积压播报")
	ctrl.reset_scene_input()
	ctrl.start_push_to_talk()
	check.call(ctrl.scene_reset_pending() and not ctrl.ptt_held and ctrl._cmd_queue.size() == 33,
		"full queue lost scene reset or admitted a new PTT before confirmation")
	ctrl._cmd_inflight = ctrl._cmd_queue.pop_front()
	var body: Dictionary = JSON.parse_string(ctrl._cmd_inflight.body)
	check.call(body.get("controller_epoch") == 1, "scene reset not bound to current controller")
	ctrl.reset_scene_input()
	ctrl.reset_scene_input()
	check.call(ctrl._cmd_queue.size() == 33, "overlapping resets did not coalesce")
	_poll(ctrl, 4, [
		{"seq":2, "kind":"asr_partial", "text":"旧预览", "trigger_mode":"hands_free_vad"},
		{"seq":3, "kind":"barge_in", "trigger_mode":"hands_free_barge_in"}, _final(4, "旧指令")])
	_ack(ctrl, {"ok":true, "controller_epoch":1, "vad_valid_after_seq":4})
	_poll(ctrl, 5, [_final(5, "仍在重置")])
	ctrl._cmd_inflight = ctrl._cmd_queue.pop_front()
	_ack(ctrl, {"ok":true, "controller_epoch":1, "vad_valid_after_seq":7})
	_poll(ctrl, 2, [])
	_poll(ctrl, 8, [_final(6, "迟到"), _final(7, "边界"), _final(8, "新指令")])
	_poll(ctrl, 8, [_final(8, "新指令")])
	check.call(delivered == ["新指令"] and not ctrl.scene_reset_pending(), "old scene delivery: " + str(delivered))
	ctrl.reset_scene_input()
	ctrl._cmd_inflight = ctrl._cmd_queue.pop_front()
	ctrl.reset_scene_input()
	_poll(ctrl, 1, [], 2)
	check.call(not ctrl.scene_reset_pending() and ctrl._controller_epoch == 2, "replacement inherited pending reset")
	ctrl.free()

	for response in [{}, {"ok":true, "controller_epoch":1},
			{"ok":true, "controller_epoch":"1", "vad_valid_after_seq":2},
			{"ok":true, "controller_epoch":2, "vad_valid_after_seq":2}]:
		ctrl = MotVoiceCompanionController.new()
		_poll(ctrl, 1, [])
		ctrl.reset_scene_input()
		ctrl._cmd_inflight = ctrl._cmd_queue.pop_front()
		ctrl.set_interaction_mode("dual_active")
		if response.is_empty():
			ctrl._on_cmd_completed(false, 0, PackedByteArray())
		else:
			_ack(ctrl, response)
		check.call(not ctrl.online and ctrl.interaction_mode == "off" and ctrl._controller_epoch == 0 \
			and ctrl._cmd_queue.is_empty(), "unconfirmed reset kept an input grant or pending reopen")
		ctrl.free()
