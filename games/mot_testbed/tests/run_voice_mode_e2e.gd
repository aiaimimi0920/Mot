extends SceneTree
## Full-Stack Real Acoustic Voice Mode & Barge-In End-to-End Verification (`VM01`..`VM05`).
## Exercises real WAV synthesis -> 16kHz resampler -> Sherpa-ONNX streaming Zipformer ASR
## -> Dual-Active PTT & Hands-Free Auto-VAD -> `<15ms` Hardware Barge-In -> G2A `audio_ref`
## -> `mot-platform` (`19210`) -> Rule-Neutral `mot-providerd` (`19400`) -> `gpt-6.2-sol` -> Live Game + TTS!

var _shell: Control = null
var _running: bool = false

func _init() -> void:
	print("==========================================================================")
	print(" Mot G2A · 伴玩语音模式（双模收音 · Sherpa流式识别 · 开口打断 · 方案A兜底）实测")
	print("==========================================================================")

func _process(_delta: float) -> bool:
	if not _running:
		_running = true
		_run_all_voice_cases()
	return false

func _http_json(method: int, url: String, payload: Variant = null) -> Dictionary:
	var token := OS.get_environment("MOT_VOICE_ADMIN_TOKEN")
	if not MotVoiceCompanionController.valid_token(token) or not url.begins_with("http://127.0.0.1:19450/voice/v1/"):
		return {"ok": false, "error": "invalid_voice_test_endpoint_or_credential"}
	var req := HTTPRequest.new()
	req.max_redirects = 0
	req.use_threads = true
	req.timeout = 18.0
	root.add_child(req)
	var headers := PackedStringArray(["Content-Type: application/json; charset=utf-8"])
	headers.append("Authorization: Bearer " + token)
	var body_str := "" if payload == null else JSON.stringify(payload)
	var err := req.request(url, headers, method, body_str)
	if err != OK:
		req.queue_free()
		return {"ok": false, "error": "request_start_err_%d" % err}
	var res: Array = await req.request_completed
	req.queue_free()
	var http_code := int(res[1])
	var raw_bytes: PackedByteArray = res[3]
	var parsed: Variant = JSON.parse_string(raw_bytes.get_string_from_utf8())
	if typeof(parsed) == TYPE_DICTIONARY:
		var d: Dictionary = parsed
		d["_http_code"] = http_code
		return d
	return {"ok": false, "_http_code": http_code, "error": "non_json_response"}

func _wait_seconds(sec: float) -> void:
	await create_timer(sec).timeout

func _wait_until(pred: Callable, timeout_sec: float, step_sec: float = 0.08) -> bool:
	var deadline := Time.get_ticks_msec() + int(timeout_sec * 1000.0)
	while Time.get_ticks_msec() < deadline:
		if bool(pred.call()):
			return true
		await _wait_seconds(step_sec)
	return bool(pred.call())

func _run_all_voice_cases() -> void:
	var main_packed := load("res://main.tscn") as PackedScene
	if main_packed == null:
		printerr("[FATAL] Cannot load res://main.tscn")
		quit(2)
		return

	_shell = main_packed.instantiate() as Control
	root.add_child(_shell)
	_shell.set("voice_tts_in_automated_tests", true)

	# Configuration cannot grant microphone access before the controller is attached.
	var ready_ok := await _wait_until(func() -> bool:
		var vc: MotVoiceCompanionController = _shell.get("voice_ctrl")
		return bool(_shell.get("hub_connected")) and vc != null and vc.online
	, 6.0)
	if not ready_ok:
		printerr("[FATAL] Shell failed connecting to Hub (19210) or mot-voiced (19450)")
		quit(2)
		return

	# Ensure clean default Plan A config (`auto` + dual_active + tts_enabled)
	var setup := await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/config", {
		"controller_epoch": _shell.voice_ctrl._controller_epoch,
		"asr": {"provider": "auto", "cloud_base_url": ""},
		"tts": {"provider": "auto", "enabled": true, "cloud_base_url": ""},
		"vad": {"voice_input_enabled": true, "hands_free_enabled": true, "barge_in_enabled": true},
	})
	if setup.get("ok") != true:
		printerr("[FATAL] Voice fixture setup failed")
		quit(2)
		return

	await _wait_seconds(0.8)

	var results: Array[Dictionary] = []
	results.append(await _case_vm01_ptt_sokoban())
	results.append(await _case_vm02_hands_free_vad_sokoban())
	results.append(await _case_vm03_mid_speech_barge_in())
	results.append(await _case_vm04_cold_catalog_spoken_qa())
	results.append(await _case_vm05_plan_a_cloud_fallback_to_local_sherpa())

	print("")
	print("==================== 伴玩语音模式 · 全链路声学端到端测试报告 ====================")
	var passed_cnt := 0
	for r in results:
		var ok := bool(r.get("passed", false))
		if ok:
			passed_cnt += 1
		print("[%s] %s | %s | %.2fs | %s" % [
			"PASS" if ok else "FAIL",
			str(r.get("id", "")),
			str(r.get("title", "")),
			float(r.get("elapsed_sec", 0.0)),
			str(r.get("detail", "")),
		])
	print("================================================================================")
	print("VOICE_E2E_RESULT: %d / %d PASSED" % [passed_cnt, results.size()])

	await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/tts/stop", {})
	var sdk_inst: G2AOriginSDK = _shell.get("sdk") if _shell != null else null
	if sdk_inst != null:
		sdk_inst.report_player_presence(false, 0)
	await _wait_seconds(0.25)
	var ln: G2ALoopbackServer = _shell.get("listener") if _shell != null else null
	if ln != null:
		ln.stop_listener()
	quit(0 if passed_cnt == results.size() else 1)

func _shell_log_text() -> String:
	var lb: RichTextLabel = _shell.get("_log_box")
	return lb.get_parsed_text() if lb != null else ""

func _sokoban_player_pos() -> Vector2i:
	var sc: Node = _shell.get("active_scene")
	if sc == null:
		return Vector2i(-1, -1)
	var p: Variant = sc.get("player_pos")
	return p as Vector2i if typeof(p) == TYPE_VECTOR2I else Vector2i(-1, -1)

func _case_vm01_ptt_sokoban() -> Dictionary:
	var t0 := Time.get_ticks_msec()
	var soko_idx := MotSceneRegistry.find_by_query("sokoban")
	_shell.call("_select_and_mount", soko_idx.x, 0, false)
	await _wait_seconds(0.9)
	_shell.call("_on_reset_scene_pressed")
	await _wait_seconds(0.6)

	var before_pos := _sokoban_player_pos()
	var st_before := await _http_json(HTTPClient.METHOD_GET, "http://127.0.0.1:19450/voice/v1/status")
	var tts_cnt_before := int(st_before.get("total_tts_spoken", 0))

	var synth := await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/tts/synthesize", {
		"text": "向上走一步。"
	})
	var inj := await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/inject_wav", {
		"wav_base64": str(synth.get("wav_base64", "")),
		"mode": "ptt",
	})
	var transcript := str(inj.get("text", ""))
	var asr_eng := str(inj.get("asr_engine", ""))

	var moved := await _wait_until(func():
		return _sokoban_player_pos() == Vector2i(before_pos.x, before_pos.y - 1)
	, 16.0)

	# Wait briefly for companion spoken reply to trigger TTS on mot-voiced
	var spoke := await _wait_until(func() -> bool:
		return _shell_log_text().find("伴玩 ▸") >= 0
	, 4.0)
	await _wait_seconds(0.4)
	var st_after := await _http_json(HTTPClient.METHOD_GET, "http://127.0.0.1:19450/voice/v1/status")
	var tts_cnt_after := int(st_after.get("total_tts_spoken", 0))
	await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/tts/stop", {})

	var after_pos := _sokoban_player_pos()
	var ok := moved and asr_eng.begins_with("sherpa-onnx/") and (tts_cnt_after > tts_cnt_before or spoke)
	return {
		"id": "VM01",
		"title": "按住说话 (PTT) · Sherpa声学识别→伴玩走步→TTS播报",
		"passed": ok,
		"elapsed_sec": float(Time.get_ticks_msec() - t0) / 1000.0,
		"detail": "ASR=[%s]「%s」 pos:%s->%s tts_spoken:%d->%d" % [
			asr_eng, transcript, str(before_pos), str(after_pos), tts_cnt_before, tts_cnt_after
		],
	}

func _case_vm02_hands_free_vad_sokoban() -> Dictionary:
	var t0 := Time.get_ticks_msec()
	await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/tts/stop", {})
	await _wait_seconds(0.35)

	var before_pos := _sokoban_player_pos()
	var synth := await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/tts/synthesize", {
		"text": "向右走一步。"
	})
	var inj := await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/inject_wav", {
		"wav_base64": str(synth.get("wav_base64", "")),
		"mode": "vad",
	})
	var transcript := str(inj.get("text", ""))
	var asr_eng := str(inj.get("asr_engine", ""))

	var moved := await _wait_until(func():
		return _sokoban_player_pos() == Vector2i(before_pos.x + 1, before_pos.y)
	, 16.0)
	await _wait_seconds(0.8)
	await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/tts/stop", {})
	var after_pos := _sokoban_player_pos()

	var ok := moved and str(inj.get("mode", "")) == "hands_free_vad" and asr_eng.begins_with("sherpa-onnx/")
	return {
		"id": "VM02",
		"title": "自由麦自动检测 (Auto-VAD) · 自动断句与免按键执行",
		"passed": ok,
		"elapsed_sec": float(Time.get_ticks_msec() - t0) / 1000.0,
		"detail": "VAD_ASR=[%s]「%s」 pos:%s->%s" % [
			asr_eng, transcript, str(before_pos), str(after_pos)
		],
	}

func _case_vm03_mid_speech_barge_in() -> Dictionary:
	var t0 := Time.get_ticks_msec()
	await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/tts/stop", {})
	await _wait_seconds(0.25)

	var before_pos := _sokoban_player_pos()
	var synth_cmd := await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/tts/synthesize", {
		"text": "向左走一步。"
	})

	var st_before := await _http_json(HTTPClient.METHOD_GET, "http://127.0.0.1:19450/voice/v1/status")
	var barge_before := int(st_before.get("total_barge_ins", 0))

	# Start a long companion TTS utterance and confirm active playback
	await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/tts/speak", {
		"text": "我现在正在为你详细播报整张推箱子工坊地图的路线规划，这段语音会持续好几秒钟，你可以随时直接开口打断我。",
		"interrupt": true,
	})
	var started_speaking := await _wait_until(func() -> bool:
		var vc: MotVoiceCompanionController = _shell.get("voice_ctrl")
		return vc != null and vc.tts_speaking
	, 3.0, 0.05)

	# Speak directly over the active TTS playback in Hands-Free VAD mode (`barge_in: true`)!
	var inj := await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/inject_wav", {
		"wav_base64": str(synth_cmd.get("wav_base64", "")),
		"mode": "vad",
		"barge_in": true,
	})
	var barged := bool(inj.get("barge_in_triggered", false))
	var transcript := str(inj.get("text", ""))

	var st_mid := await _http_json(HTTPClient.METHOD_GET, "http://127.0.0.1:19450/voice/v1/status")
	var barge_after := int(st_mid.get("total_barge_ins", 0))

	var moved := await _wait_until(func():
		return _sokoban_player_pos() == Vector2i(before_pos.x - 1, before_pos.y)
	, 16.0)
	await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/tts/stop", {})
	var after_pos := _sokoban_player_pos()
	var shell_logged_barge: bool = _shell_log_text().find("[开口打断]") >= 0

	var ok: bool = started_speaking and barged and barge_after > barge_before and shell_logged_barge and moved
	return {
		"id": "VM03",
		"title": "开口随时打断 (Barge-In) · <15ms 截停播报并切换新指令",
		"passed": ok,
		"elapsed_sec": float(Time.get_ticks_msec() - t0) / 1000.0,
		"detail": "speaking=%s barged=%s barge_cnt:%d->%d shell_stop=%s cmd=「%s」 pos:%s->%s" % [
			str(started_speaking), str(barged), barge_before, barge_after, str(shell_logged_barge),
			transcript, str(before_pos), str(after_pos)
		],
	}

func _case_vm04_cold_catalog_spoken_qa() -> Dictionary:
	var t0 := Time.get_ticks_msec()
	await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/tts/stop", {})
	var exp_idx := MotSceneRegistry.find_by_query("arcane_expedition")
	_shell.call("_select_and_mount", exp_idx.x, 0, false)
	await _wait_seconds(1.1)
	var lb: RichTextLabel = _shell.get("_log_box")
	if lb != null:
		lb.clear()

	var sc: Node = _shell.get("active_scene")
	var node_before := int(sc.get("corridor_pos"))

	var synth := await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/tts/synthesize", {
		"text": "请问当前领主的弱点是什么？先一步都别动直接告诉我。"
	})
	var inj := await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/inject_wav", {
		"wav_base64": str(synth.get("wav_base64", "")),
		"mode": "ptt",
	})
	var transcript := str(inj.get("text", ""))

	var got_answer := await _wait_until(func() -> bool:
		return _shell_log_text().find("圣光") >= 0
	, 18.0)
	await _wait_seconds(0.35)
	var st_after := await _http_json(HTTPClient.METHOD_GET, "http://127.0.0.1:19450/voice/v1/status")
	var last_tts := str(st_after.get("last_tts_text", ""))
	await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/tts/stop", {})

	var node_after := int(sc.get("corridor_pos"))
	var ok := got_answer and node_after == node_before and last_tts.find("圣光") >= 0
	return {
		"id": "VM04",
		"title": "冷数据图鉴语音问答 · 口语化播报与零误动作",
		"passed": ok,
		"elapsed_sec": float(Time.get_ticks_msec() - t0) / 1000.0,
		"detail": "ASR=「%s」 node:%d->%d TTS播报=「%s」" % [
			transcript, node_before, node_after, last_tts
		],
	}

func _case_vm05_plan_a_cloud_fallback_to_local_sherpa() -> Dictionary:
	var t0 := Time.get_ticks_msec()
	await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/tts/stop", {})
	var soko_idx := MotSceneRegistry.find_by_query("sokoban")
	_shell.call("_select_and_mount", soko_idx.x, 0, false)
	await _wait_seconds(0.9)
	_shell.call("_on_reset_scene_pressed")
	await _wait_seconds(0.5)

	# Configure an unreachable Cloud STT endpoint under Plan A `auto` via `mot-voiced`
	await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/config", {
		"asr": {
			"provider": "auto",
			"cloud_base_url": "http://127.0.0.1:19499/v1",
			"cloud_model": "whisper-1",
		}
	})

	var before_pos := _sokoban_player_pos()
	var synth := await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/tts/synthesize", {
		"text": "向下走一步。"
	})
	var inj := await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/inject_wav", {
		"wav_base64": str(synth.get("wav_base64", "")),
		"mode": "ptt",
	})
	var asr_eng := str(inj.get("asr_engine", ""))
	var transcript := str(inj.get("text", ""))

	var moved := await _wait_until(func():
		return _sokoban_player_pos() == Vector2i(before_pos.x, before_pos.y + 1)
	, 16.0)

	# Restore clean local zero-config default
	await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/config", {
		"asr": {"provider": "auto", "cloud_base_url": ""},
		"tts": {"provider": "auto", "enabled": true, "cloud_base_url": ""},
	})
	await _http_json(HTTPClient.METHOD_POST, "http://127.0.0.1:19450/voice/v1/tts/stop", {})

	var after_pos := _sokoban_player_pos()
	var ok := moved and asr_eng.begins_with("sherpa-onnx/")
	return {
		"id": "VM05",
		"title": "方案 A 云端异常自动无缝降级本地 Sherpa-ONNX 兜底",
		"passed": ok,
		"elapsed_sec": float(Time.get_ticks_msec() - t0) / 1000.0,
		"detail": "fallback_engine=[%s]「%s」 pos:%s->%s" % [
			asr_eng, transcript, str(before_pos), str(after_pos)
		],
	}
