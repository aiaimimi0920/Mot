extends SceneTree
## Run with MiDot --headless --path <testbed> --script res://tests/perf_module_four.gd.

const Shell = preload("res://core/testbed_shell.gd")
const SAMPLES := 7
const CASES := ["jcs", "strict_json", "sdk_dirty", "voice_ui"]
const COUNTS := [500, 1000, 500, 2000]

var _document: Dictionary
var _wire: String
var _snapshot: Dictionary
var _grants: Array = []
var _shell: Control
var _sdk: G2AOriginSDK
var _failed := false

func _init() -> void:
	_snapshot = {
		"阶段": "等待操作", "环境": {"区域": ["北侧通道", "中央广场", "东侧入口"], "说明": "路径包含「入口」与\"出口\"\n第二行"},
		"观察": {"\uE000": "BMP", "🧭": "补充平面", "计数": 42, "已就绪": true}
	}
	for i in range(16):
		_grants.append({"method_id": "fixture.action_%02d" % i, "actor": "player", "readiness": "ready",
			"targets": [{"target_id": "target-%02d" % i, "label": "中文目标", "rank": i}]})
	_document = {"slot_id": "benchmark", "epoch": 1, "rev": 42, "state_brief": _snapshot, "active_methods": _grants}
	_wire = JSON.stringify({"g2a_version": "0.0.1", "request_id": "perf-module-four", "timestamp_ms": 1796774400000,
		"operation": "origin.sync", "payload": _document, "extensions": {}}, "  ")
	_sdk = G2AOriginSDK.new() # Detached: queues real envelopes but never opens an HTTP worker.
	_sdk.slot_id = "benchmark"
	_sdk.bind_state_module("sample", func(): return _snapshot, func(): return _grants)
	_sdk.flush_full_sync()
	_check(_sdk._outbound_queue.size() == 1, "full baseline was not queued")
	_sdk._outbound_queue.clear()
	_setup_voice_ui()
	var samples: Array = [[], [], [], []]
	for round_index in range(SAMPLES + 1):
		for offset in range(CASES.size()):
			var case_index := (round_index + offset) % CASES.size()
			var elapsed := _measure(case_index, COUNTS[case_index])
			if round_index > 0:
				samples[case_index].append(elapsed)
	for i in range(CASES.size()):
		samples[i].sort()
		print("MOT_PERF4 %s calls=%d median_us=%d samples=%s" %
			[CASES[i], COUNTS[i], samples[i][SAMPLES >> 1], str(samples[i])])
	_sdk.free()
	_shell.free()
	quit(1 if _failed else 0)

func _setup_voice_ui() -> void:
	_shell = Shell.new()
	_shell.voice_ctrl = MotVoiceCompanionController.new()
	_shell._ptt_btn = Button.new()
	_shell._vad_btn = Button.new()
	_shell._tts_btn = Button.new()
	_shell._voice_level_label = Label.new()
	_shell._voice_status_label = Label.new()
	_shell._feedback_label = Label.new()
	_shell._feedback_panel = PanelContainer.new()
	for node in [_shell.voice_ctrl, _shell._ptt_btn, _shell._vad_btn, _shell._tts_btn,
		_shell._voice_level_label, _shell._voice_status_label, _shell._feedback_label, _shell._feedback_panel]:
		_shell.add_child(node)
	_shell.voice_ctrl.online = true
	_shell.voice_ctrl.active_asr_route = "sherpa"

func _measure(case_index: int, count: int) -> int:
	var start := Time.get_ticks_usec()
	match case_index:
		0:
			for _i in range(count):
				var canonical := G2AJcs.canonicalize(_document)
				var digest := G2AJcs.compute_sha256("g2a.brief.v1", _document)
				if canonical.is_empty() or digest.length() != 71:
					_check(false, "JCS did not return canonical bytes and digest")
		1:
			for _i in range(count):
				var parsed := G2AStrictJson.parse(_wire)
				if not parsed["ok"] or parsed["data"]["payload"]["active_methods"].size() != 16:
					_check(false, "strict parser did not return the envelope")
		2:
			for i in range(count):
				var changed := i % 2 == 0
				if changed:
					_snapshot["观察"]["计数"] += 1
				if _sdk.flush_dirty_sync() != changed:
					_check(false, "expected alternating delta and quiet skip")
				if changed:
					if _sdk._outbound_queue.size() != 1 or _sdk._outbound_queue[0]["payload"]["mode"] != "delta":
						_check(false, "changed frame was not queued as a delta")
					_sdk._outbound_queue.clear()
		3:
			for i in range(count):
				# Most polls repeat the previous state; exercise transitions too.
				var phase := i >> 6
				_shell.voice_ctrl.mic_rms = float(phase % 9) / 224.0
				_shell.voice_ctrl.capturing = phase % 4 == 1
				_shell.voice_ctrl.tts_speaking = phase % 4 == 2
				_shell._refresh_voice_ui()
				_shell._set_feedback("正在等待指令", phase % 8 == 3)
	var elapsed := Time.get_ticks_usec() - start
	if case_index == 3:
		_check(_shell._voice_level_label.text.length() == 8 and _shell._feedback_label.text == "正在等待指令",
			"voice refresh did not update controls")
	return elapsed

func _check(condition: bool, detail: String) -> void:
	if not condition and not _failed:
		_failed = true
		push_error(detail)
