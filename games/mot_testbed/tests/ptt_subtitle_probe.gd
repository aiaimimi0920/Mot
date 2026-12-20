extends SceneTree
## Opt-in rendered probe. The Rust test controls WAV pacing and the loopback servers.

const Main = preload("res://main.tscn")
const InputTrace = preload("res://tests/ptt_input_trace.gd")
const SUBTITLE_PREFIX := "🎙 语音执行："
var _shell: Node
var _samples: Array[Dictionary] = []
var _events: Array[Dictionary] = []
var _accepted: Array[String] = []
var _accepted_usec: int = 0
var _received: Dictionary = {}
var _commits: int = 0
var _draws: int = 0
var _release_usec: int = 0
var _updated_usec: int = 0

func _initialize() -> void:
	_run.call_deferred()

func _run() -> void:
	var dir := OS.get_environment("MOT_PTT_UI_DIR").replace("\\", "/")
	var count := OS.get_environment("MOT_PTT_UI_SAMPLES").to_int()
	var loopback := RegEx.create_from_string("^http://127\\.0\\.0\\.1:[0-9]+$")
	var voice_url := OS.get_environment("MOT_VOICE_URL")
	var runtime_file := OS.get_environment("G2A_HUB_RUNTIME_FILE").replace("\\", "/")
	if dir == "" or count <= 0 or DisplayServer.get_name() == "headless" \
			or loopback.search(voice_url) == null or OS.get_environment("MOT_ORIGIN_URL") != voice_url \
			or runtime_file != dir.path_join("unused-runtime.json") \
			or FileAccess.file_exists(dir.path_join("unused-runtime.json")) \
			or FileAccess.file_exists(dir.path_join("unused-runtime.json.pairing.json")):
		_fail("expected isolated loopback fixture and a rendered window")
		return

	_shell = Main.instantiate()
	root.add_child(_shell)
	var controller: MotVoiceCompanionController = _shell.voice_ctrl
	var trace := InputTrace.new()
	trace.controller = controller
	controller._cmd_http = trace.command
	# Godot dispatches _input in reverse tree order, so observe before the shell consumes V.
	root.add_child(trace)
	root.focus_exited.connect(trace.record_focus_exit)
	# Preserve the production handler; place clocks on either side of it.
	var original := Callable(_shell, "_on_voice_utterance_committed")
	controller.utterance_committed.disconnect(original)
	controller.utterance_committed.connect(_on_received)
	controller.utterance_committed.connect(original)
	controller.utterance_committed.connect(_on_label_updated)
	controller.status_updated.connect(_on_status)
	_shell.sdk.outbound_accepted.connect(_on_origin_accepted)
	RenderingServer.frame_post_draw.connect(_on_draw)
	if not await _wait_for(func(): return controller.online and _shell.hub_connected and _draws > 0):
		_fail("testbed did not connect or draw")
		return

	for i in range(count):
		if not await _wait_for(root.has_focus):
			_fail("testbed window did not receive focus")
			return
		_received = {}
		_accepted_usec = 0
		_updated_usec = 0
		_release_usec = 0
		var focus_exits := trace.focus_exits
		_inject_v(true)
		var marker := dir.path_join("release-%d" % i)
		if not await _wait_for(func(): return FileAccess.file_exists(marker), 35000):
			_fail("WAV injection did not complete")
			return
		if not controller.ptt_held:
			_fail("recording canceled before the injected release (focus_exits=%d)" % (trace.focus_exits - focus_exits))
			return
		_release_usec = Time.get_ticks_usec()
		var release_ms := _epoch_ms()
		_inject_v(false)
		if not await _wait_for(func(): return _commits > i and _accepted.size() > i and _events.size() > i and _received.has("draw_usec")):
			_fail("missing commit, matching status event, Origin receipt or subtitle draw: %s" % [
				str([_commits, _events.size(), _accepted.size(), _received])])
			return
		# Let the losing route and any queued duplicate finish before advancing.
		await create_timer(0.5).timeout
		var final: Dictionary = _events[i]
		var expected := str(final.get("text", ""))
		var sample := trace.stop_timings(_release_usec)
		print("MOT_PTT_UI_TRANSPORT sample=%d %s" % [i, JSON.stringify(sample)])
		if expected.is_empty() or _commits != i + 1 or _events.size() != i + 1 \
				or _accepted.size() != i + 1 or _accepted[i] != expected \
				or _received["text"] != expected or _received["engine"] != final["engine"] \
				or _received["trigger"] != "push_to_talk" \
				or _shell._feedback_label.text != SUBTITLE_PREFIX + expected:
			_fail("subtitle, final event and single Origin command did not agree: %s" % str({
				"label": _shell._feedback_label.text, "final": expected, "commit": _received,
				"commits": _commits, "events": _events.size(), "accepted": _accepted.size(),
			}))
			return
		var signal_to_draw_ms := (int(_received["draw_usec"]) - int(_received["usec"])) / 1000.0
		var final_to_signal_ms := float(_received["epoch_ms"]) - float(final["timestamp_ms"])
		sample.merge({
			"seq": final["seq"], "text": expected, "engine": _received["engine"],
			"path": _received["path"], "final_epoch_ms": final["timestamp_ms"],
			"release_epoch_ms": release_ms, "signal_epoch_ms": _received["epoch_ms"],
			"signal_to_label_ms": (_updated_usec - int(_received["usec"])) / 1000.0,
			"label_to_draw_ms": (int(_received["draw_usec"]) - _updated_usec) / 1000.0,
			"final_to_draw_ms": final_to_signal_ms + signal_to_draw_ms,
			"final_to_origin_receipt_ms": final_to_signal_ms + (_accepted_usec - int(_received["usec"])) / 1000.0,
			"release_to_draw_ms": (int(_received["draw_usec"]) - _release_usec) / 1000.0,
			"reply_to_signal_ms": (int(_received["usec"]) - trace.command.stop_reply_usec) / 1000.0
				if _received["path"] == "stop_reply" else null,
			"reported_fps": Engine.get_frames_per_second(),
			"max_fps": Engine.max_fps,
			"vsync_mode": DisplayServer.window_get_vsync_mode(),
		})
		_samples.append(sample)
		print("MOT_PTT_UI_CLIENT ", JSON.stringify(sample))
	var output := FileAccess.open(dir.path_join("samples.json"), FileAccess.WRITE)
	if output == null:
		_fail("cannot write samples.json")
		return
	output.store_string(JSON.stringify(_samples))
	output.close()
	quit()

func _inject_v(pressed: bool) -> void:
	var event := InputEventKey.new()
	event.keycode = KEY_V
	event.pressed = pressed
	Input.parse_input_event(event)
	Input.flush_buffered_events()

func _on_received(text: String, trigger: String, engine: String, _barge_in: bool) -> void:
	_commits += 1
	_received = {
		"text": text, "trigger": trigger, "engine": engine,
		"path": "stop_reply" if _shell.voice_ctrl.dispatching_fast_ptt_commit else "status",
		"usec": Time.get_ticks_usec(), "epoch_ms": _epoch_ms(),
	}

func _on_label_updated(text: String, _trigger: String, _engine: String, _barge_in: bool) -> void:
	if _release_usec > 0 and _shell._feedback_label.is_visible_in_tree() \
			and _shell._feedback_label.text == SUBTITLE_PREFIX + text:
		_updated_usec = Time.get_ticks_usec()

func _on_draw() -> void:
	_draws += 1
	if _updated_usec > 0 and not _received.has("draw_usec") \
			and _shell._feedback_label.text == SUBTITLE_PREFIX + str(_received["text"]):
		_received["draw_usec"] = Time.get_ticks_usec()

func _on_status(_online: bool, summary: Dictionary) -> void:
	if summary.get("mic_hw_active", false):
		_fail("physical microphone must remain off")
	for event in summary.get("events", []):
		if event.get("kind") == "asr_final" and (_events.is_empty() or event["seq"] > _events[-1]["seq"]):
			_events.append(event)

func _on_origin_accepted(operation: String, _id: String, payload: Dictionary) -> void:
	if operation == "origin.player_event" and payload.get("kind") == "player_command":
		_accepted_usec = Time.get_ticks_usec()
		_accepted.append(str(payload["text"]))

func _wait_for(condition: Callable, timeout_ms: int = 12000) -> bool:
	var deadline := Time.get_ticks_msec() + timeout_ms
	while not condition.call():
		if Time.get_ticks_msec() >= deadline:
			return false
		await process_frame
	return true

func _epoch_ms() -> float:
	return Time.get_unix_time_from_system() * 1000.0

func _fail(detail: String) -> void:
	push_error("MOT_PTT_UI_FAIL " + detail)
	quit(1)
