class_name MotVoiceCompanionController
extends Node
## In-game real-time Voice Mode controller connecting Godot/MiDot (`testbed_shell.gd`)
## to the local Rust Voice Sidecar (`mot-voiced` at `http://127.0.0.1:19450`).
## Input is off until explicitly enabled for this voice service session:
##   1. Push-to-Talk (`按住说话`: hold `V` key or hold the in-game Mic button)
##   2. Hands-Free Auto-VAD (`自由麦自动收音`) with speech-triggered Barge-In

const VoiceHttpChannel = preload("res://core/voice_http_channel.gd")
const SCENE_RESET := "/voice/v1/controller/reset"

signal status_updated(online: bool, summary: Dictionary)
signal partial_subtitle_changed(text: String, trigger_mode: String)
signal utterance_committed(text: String, trigger_mode: String, asr_engine: String, barge_in: bool)
signal barge_in_triggered(reason: String)
signal tts_speaking_changed(speaking: bool, text: String)
signal tts_stop_outcome_changed(state: String)

var voice_url: String = "http://127.0.0.1:19450"
var online: bool = false
var interaction_mode: String = "off" # "dual_active" | "push_to_talk_only" | "off"
var hands_free_enabled: bool = false
var tts_enabled: bool = true
var tts_speaking: bool = false
var capturing: bool = false
var capture_mode: String = "none"
var mic_rms: float = 0.0
var mic_peak: float = 0.0
var active_asr_route: String = ""
var active_tts_route: String = ""
var ptt_held: bool = false
var _held_id := ""
# Keep released sessions until one of the two delivery channels resolves them.
var _ptt_sessions: Dictionary = {}

var _latest_seq: int = -1 # -1 means bootstrap cursor on first status response without replaying historical utterances
var _controller_epoch := 0
var _vad_valid_after_seq := 0
var _vad_revoking := false
var _fast_dispatched_seqs: Dictionary = {}
var barge_in_precedes_fast_commit: bool = false # Set only while emitting a delayed barge-in event.
var dispatching_fast_ptt_commit: bool = false # Set only during the stop-response signal.
var _poll_http := VoiceHttpChannel.new(2500)
var _poll_busy: bool = false
var _poll_accum: float = 0.0

var _cmd_http := VoiceHttpChannel.new(12000)
var _cmd_busy: bool = false
var _cmd_queue: Array[Dictionary] = []
var _cmd_inflight: Dictionary = {}
var _cmd_retry_after_ms: int = 0
var _tts_stop_seq := 0
var _playback_connection := 0
var _tts_preference_revision := 0
var _tts_preference_pending := 0
var _tts_poll_revision := 0
var _parsed_voice_url: String = ""
var _voice_endpoint: Array = []
var _voice_token := OS.get_environment("MOT_VOICE_TOKEN")

static func valid_token(token: String) -> bool:
	return token.length() == 64 and token.is_valid_hex_number(false) \
		and not token.begins_with("+") and not token.begins_with("-")

func _ready() -> void:
	var env_voice := OS.get_environment("MOT_VOICE_URL").strip_edges()
	if env_voice != "":
		voice_url = env_voice.trim_suffix("/")

	_trigger_status_poll()

func _exit_tree() -> void:
	_controller_epoch = 0
	online = false
	_latest_seq = -1
	_ptt_sessions.clear()
	_held_id = ""
	ptt_held = false
	_cmd_queue.clear()
	_poll_http.close()
	_cmd_http.close()
	_poll_busy = false
	_cmd_busy = false
	_cmd_inflight = {}

func _process(delta: float) -> void:
	_cmd_http.pump()
	_pump_cmd_queue()
	_poll_http.pump()
	_poll_accum += delta
	# Keep a request parked while online; the server wakes it immediately on
	# speech events. The capture timeout still sets the idle meter refresh rate.
	if not _poll_busy and ((online and _latest_seq >= 0) or _poll_accum >= 1.0):
		_trigger_status_poll()

func start_push_to_talk() -> void:
	if ptt_held or not online or interaction_mode == "off" or _ptt_sessions.size() >= 32 or scene_reset_pending():
		return
	if _cmd_inflight.get("input_mode") == "off" or _cmd_queue.any(func(item): return item.get("input_mode") == "off"):
		return
	_held_id = Crypto.new().generate_random_bytes(16).hex_encode()
	if _held_id.length() != 32:
		return
	_ptt_sessions[_held_id] = false
	ptt_held = true
	capturing = true
	capture_mode = "push_to_talk"
	_enqueue_cmd("POST", "/voice/v1/ptt/start", {"capture_id": _held_id})

func stop_push_to_talk() -> void:
	if not ptt_held:
		return
	ptt_held = false
	var id := _held_id
	_held_id = ""
	_ptt_sessions[id] = true
	_enqueue_cmd("POST", "/voice/v1/ptt/stop", {"capture_id": id})

func cancel_push_to_talk() -> void:
	if _ptt_sessions.is_empty():
		return
	var id := str(_ptt_sessions.keys()[0])
	_ptt_sessions.clear()
	_held_id = ""
	ptt_held = false
	# Don't wait behind a possibly slow recognizer. An older stop reaching the
	# server later cannot consume the next recording because the ids differ.
	if _cmd_inflight.get("path") == "/voice/v1/ptt/stop":
		_cmd_http.close()
		_cmd_busy = false
		_cmd_inflight = {}
	if capture_mode == "push_to_talk":
		capturing = false
		capture_mode = "none"
	# Don't start a queued recording after losing focus, or commit a queued release.
	for i in range(_cmd_queue.size() - 1, -1, -1):
		if _cmd_queue[i]["path"] in ["/voice/v1/ptt/start", "/voice/v1/ptt/stop"]:
			_cmd_queue.remove_at(i)
	_cmd_queue.push_front({
		"method": HTTPClient.METHOD_POST,
		"path": "/voice/v1/ptt/cancel",
		"ptt_connection": _playback_connection,
		"body": JSON.stringify({"capture_id": id}),
		"capture_id": id,
		"attempt": 0,
	})
	_pump_cmd_queue()

func toggle_hands_free() -> void:
	set_interaction_mode("push_to_talk_only" if hands_free_enabled else "dual_active")

func _is_scene_reset(item: Dictionary) -> bool:
	return item.get("path") == SCENE_RESET

func scene_reset_pending() -> bool:
	return _is_scene_reset(_cmd_inflight) or _cmd_queue.any(_is_scene_reset)

func reset_scene_input() -> void:
	cancel_push_to_talk()
	# One pending reset covers all changes before its send. A change during
	# an in-flight reset needs one more boundary, even with a full TTS queue.
	if _controller_epoch <= 0 or _cmd_queue.any(_is_scene_reset):
		return
	_cmd_queue.push_front({
		"method": HTTPClient.METHOD_POST,
		"path": SCENE_RESET,
		"body": JSON.stringify({"controller_epoch": _controller_epoch}),
	})
	_pump_cmd_queue()

func set_interaction_mode(mode_name: String) -> void:
	if mode_name not in ["off", "push_to_talk_only", "dual_active"] or (not online and mode_name != "off"):
		return
	# Don't wait for a command acknowledgement to stop dispatching automatic input.
	if mode_name != "dual_active":
		_vad_revoking = true
	if mode_name == "off":
		cancel_push_to_talk()
	# Keep a pending revocation ahead of a subsequent re-enable. Collapsing
	# off -> dual into dual alone would keep yesterday's audio grant alive.
	for i in range(_cmd_queue.size() - 1, -1, -1):
		var queued := str(_cmd_queue[i].get("input_mode", ""))
		if queued == "dual_active" or (mode_name != "dual_active" and queued == "push_to_talk_only") \
				or (mode_name == "off" and queued == "off"):
			_cmd_queue.remove_at(i)
	_enqueue_cmd("POST", "/voice/v1/mode", {
		"mode": mode_name,
	})

func toggle_tts() -> void:
	var next_tts := not tts_enabled
	tts_enabled = next_tts
	_tts_preference_revision += 1
	_tts_preference_pending = _tts_preference_revision
	_enqueue_cmd("POST", "/voice/v1/mode", {
		"tts_enabled": next_tts,
	})

func speak_companion_reply(reply_text: String, interrupt_previous: bool = true) -> void:
	if not tts_enabled or not online:
		return
	var cleaned := reply_text.strip_edges()
	if cleaned == "" or cleaned == "⚡" or cleaned == "...":
		return
	_enqueue_cmd("POST", "/voice/v1/tts/speak", {
		"text": cleaned,
		"interrupt": interrupt_previous,
	})

func stop_tts() -> void:
	_tts_stop_seq += 1
	var seq := _tts_stop_seq
	if not online:
		tts_stop_outcome_changed.emit("unknown")
		return
	tts_stop_outcome_changed.emit("pending")
	_enqueue_cmd("POST", "/voice/v1/tts/stop", {}, seq)

func request_barge_in(reason: String = "game_barge_in") -> void:
	if not online:
		return
	_enqueue_cmd("POST", "/voice/v1/barge_in", {
		"reason": reason,
	})

func _trigger_status_poll() -> void:
	if _poll_busy or not is_inside_tree():
		return
	var query_seq := 0 if _latest_seq < 0 else _latest_seq
	var wait_ms := 0
	if online and _latest_seq >= 0:
		wait_ms = 70 if capturing or ptt_held else 420
	var path := "/voice/v1/controller?since_seq=%d&wait_ms=%d" % [query_seq, wait_ms]
	_poll_accum = 0.0
	_poll_busy = true
	_tts_poll_revision = _tts_preference_revision
	_poll_http.start(_get_voice_endpoint(), HTTPClient.METHOD_GET, path, "", _on_poll_completed)

func _get_voice_endpoint() -> Array:
	if _parsed_voice_url != voice_url:
		_parsed_voice_url = voice_url
		_voice_endpoint = G2AOriginSDK._parse_origin_endpoint(voice_url)
		if not _voice_endpoint.is_empty() and _voice_endpoint[1] not in ["127.0.0.1", "::1"]:
			_voice_endpoint = []
		if not _voice_endpoint.is_empty() and valid_token(_voice_token):
			_voice_endpoint.append(_voice_token)
		else:
			_voice_endpoint = []
	return _voice_endpoint

func _mark_offline() -> void:
	_fast_dispatched_seqs.clear()
	_poll_accum = 0.0
	# Do not silence a future connection with a Stop already queued here.
	var latest_stop_lost := false
	for i in range(_cmd_queue.size() - 1, -1, -1):
		var seq := int(_cmd_queue[i].get("tts_stop_seq", 0))
		if seq > 0:
			latest_stop_lost = latest_stop_lost or seq == _tts_stop_seq
			_cmd_queue.remove_at(i)
	if latest_stop_lost:
		tts_stop_outcome_changed.emit("unknown")
	if not online:
		return
	online = false
	if tts_speaking:
		tts_speaking = false
		tts_speaking_changed.emit(false, "")
	capturing = ptt_held
	capture_mode = "push_to_talk" if ptt_held else "none"
	mic_rms = 0.0
	mic_peak = 0.0
	status_updated.emit(false, {})

func _on_poll_completed(success: bool, code: int, body: PackedByteArray) -> void:
	_poll_busy = false
	var parsed: Variant = JSON.parse_string(body.get_string_from_utf8()) if success and code == 200 else null
	var epoch: Variant = parsed.get("controller_epoch") if parsed is Dictionary else null
	if (typeof(epoch) != TYPE_FLOAT and typeof(epoch) != TYPE_INT) or int(epoch) < 1 \
			or float(epoch) != float(int(epoch)) or parsed.get("ok") != true:
		_poll_http.close()
		_mark_offline()
		_retire_controller()
		return
	var data: Dictionary = parsed
	var new_controller := _controller_epoch != int(epoch)
	if new_controller:
		_retire_controller()
		_controller_epoch = int(epoch)

	var first_connect := (_latest_seq < 0)
	var server_seq := int(data.get("latest_seq", 0))
	# A fresh controller bootstraps separately. An older response on the
	# same controller must never rewind a scene or consent boundary.
	if server_seq < _latest_seq:
		return
	online = true
	interaction_mode = str(data.get("interaction_mode", "off"))
	if interaction_mode not in ["push_to_talk_only", "dual_active"]:
		interaction_mode = "off"
	hands_free_enabled = interaction_mode == "dual_active"
	if interaction_mode == "off":
		cancel_push_to_talk()
	# Poll and command use separate sockets. A pre-intent or pre-ack poll
	# must never revert the visible preference or re-enable queued speech.
	if new_controller or (_tts_preference_pending == 0 and _tts_poll_revision == _tts_preference_revision):
		var reported_tts: Variant = data.get("tts_enabled")
		if typeof(reported_tts) == TYPE_BOOL:
			tts_enabled = reported_tts

	var new_speaking := bool(data.get("tts_speaking", false))
	if new_speaking != tts_speaking:
		tts_speaking = new_speaking
		tts_speaking_changed.emit(tts_speaking, str(data.get("last_tts_text", "")))

	capturing = bool(data.get("capturing", false)) or ptt_held
	capture_mode = "push_to_talk" if ptt_held else str(data.get("capture_mode", "none"))
	if capture_mode == "push_to_talk" and _ptt_sessions.is_empty():
		capturing = false
		capture_mode = "none"
	mic_rms = float(data.get("mic_rms", 0.0))
	mic_peak = float(data.get("mic_peak", 0.0))
	active_asr_route = str(data.get("active_asr_route", ""))
	active_tts_route = str(data.get("active_tts_route", ""))

	_apply_vad_fence(data)
	if first_connect:
		# On initial connection, synchronize cursor to `latest_seq` without re-triggering stale utterances
		_latest_seq = server_seq
	else:
		var evs: Variant = data.get("events", [])
		if typeof(evs) == TYPE_ARRAY:
			for item in evs:
				if typeof(item) != TYPE_DICTIONARY:
					continue
				var ev: Dictionary = item
				var seq := int(ev.get("seq", 0))
				if seq <= _latest_seq:
					continue
				_latest_seq = seq
				_dispatch_voice_event(ev)

	# Also retire marks skipped by the initial bootstrap or a truncated event history.
	if not _fast_dispatched_seqs.is_empty():
		for seq in _fast_dispatched_seqs.keys():
			if int(seq) <= _latest_seq:
				_fast_dispatched_seqs.erase(seq)
	status_updated.emit(true, data)

func _retire_controller() -> void:
	# A replacement socket is a fresh controller, never a continuation of old input.
	var pending_stop_lost: bool = _cmd_inflight.get("tts_stop_seq", 0) == _tts_stop_seq \
			and _cmd_inflight.get("playback_connection", -1) == _playback_connection
	_playback_connection += 1
	for i in range(_cmd_queue.size() - 1, -1, -1):
		var seq := int(_cmd_queue[i].get("tts_stop_seq", 0))
		if _cmd_queue[i].has("playback_connection"):
			pending_stop_lost = pending_stop_lost or (seq > 0 and seq == _tts_stop_seq)
			_cmd_queue.remove_at(i)
	if pending_stop_lost:
		tts_stop_outcome_changed.emit("unknown")
	if _tts_preference_pending != 0:
		_tts_preference_pending = 0
		_tts_preference_revision += 1
	_controller_epoch = 0
	_latest_seq = -1
	_vad_valid_after_seq = 0
	_fast_dispatched_seqs.clear()
	hands_free_enabled = false
	interaction_mode = "off"
	if _is_scene_reset(_cmd_inflight):
		_cmd_http.close()
		_cmd_busy = false
		_cmd_inflight = {}
	for i in range(_cmd_queue.size() - 1, -1, -1):
		if _is_scene_reset(_cmd_queue[i]) or _cmd_queue[i].get("input_mode") in ["dual_active", "push_to_talk_only"]:
			_cmd_queue.remove_at(i)
	cancel_push_to_talk()

func _apply_vad_fence(data: Dictionary) -> bool:
	# The command socket can acknowledge a mode change before an older poll returns.
	# Never let that poll roll back the boundary or deliver a historical command.
	var fence: Variant = data.get("vad_valid_after_seq")
	if (typeof(fence) != TYPE_FLOAT and typeof(fence) != TYPE_INT) or int(fence) < 0 or float(fence) != float(int(fence)):
		_vad_revoking = true
		return false
	_vad_valid_after_seq = maxi(_vad_valid_after_seq, int(fence))
	if not hands_free_enabled and not _cmd_inflight.has("input_mode") and not _cmd_queue.any(_is_input_mode):
		_vad_revoking = false
	return true

func _is_input_mode(item: Dictionary) -> bool:
	return item.has("input_mode")

func _precedes_fast_ptt_commit(seq: int) -> bool:
	for fast_seq in _fast_dispatched_seqs:
		if int(fast_seq) > seq:
			return true
	return false

func _dispatch_voice_event(ev: Dictionary) -> void:
	var kind := str(ev.get("kind", ""))
	if ev.get("trigger_mode") in ["hands_free_vad", "hands_free_barge_in"]:
		if not hands_free_enabled or _vad_revoking or scene_reset_pending() or int(ev.get("seq", 0)) <= _vad_valid_after_seq:
			return
	var id := str(ev.get("capture_id", ""))
	if not id.is_empty():
		if not _ptt_sessions.has(id):
			return
		if kind == "ptt_expired":
			_ptt_sessions.erase(id)
			if id == _held_id:
				_held_id = ""
				ptt_held = false
				capturing = false
				capture_mode = "none"
			return
		if kind == "asr_final":
			if not _ptt_sessions[id]:
				return
			_ptt_sessions.erase(id)
	if kind == "barge_in":
		barge_in_precedes_fast_commit = _precedes_fast_ptt_commit(int(ev.get("seq", 0)))
		barge_in_triggered.emit(str(ev.get("trigger_mode", "barge_in")))
		barge_in_precedes_fast_commit = false
	elif kind == "asr_partial":
		# A status replay can arrive after the stop reply already displayed its final.
		if _precedes_fast_ptt_commit(int(ev.get("seq", 0))):
			return
		var ptxt := str(ev.get("text", "")).strip_edges()
		if ptxt != "":
			partial_subtitle_changed.emit(ptxt, str(ev.get("trigger_mode", "")))
	elif kind == "asr_final":
		if _fast_dispatched_seqs.erase(int(ev.get("seq", 0))):
			return
		var ftxt := str(ev.get("text", "")).strip_edges()
		if ftxt != "":
			utterance_committed.emit(
				ftxt,
				str(ev.get("trigger_mode", "push_to_talk")),
				str(ev.get("engine", "")),
				bool(ev.get("barge_in", false))
			)
	elif kind == "tts_started":
		tts_speaking = true
		tts_speaking_changed.emit(true, str(ev.get("text", "")))
	elif kind == "tts_finished" or kind == "tts_interrupted":
		tts_speaking = false
		tts_speaking_changed.emit(false, str(ev.get("text", "")))

func _enqueue_cmd(method_str: String, path: String, payload: Dictionary, tts_stop_seq: int = 0) -> void:
	var input_mode := path == "/voice/v1/mode" and payload.has("mode")
	if path == "/voice/v1/ptt/start" or (input_mode and payload["mode"] != "off"):
		# Bind at enqueue time: a delayed command must not reopen a later connection.
		payload["controller_epoch"] = _controller_epoch
	var tts_toggle: bool = path == "/voice/v1/mode" and not input_mode and payload.has("tts_enabled")
	var mute: bool = tts_toggle and payload["tts_enabled"] == false
	var playback_interrupt: bool = path in ["/voice/v1/tts/stop", "/voice/v1/barge_in"] or mute
	if playback_interrupt:
		# No old audio should start after the user requests silence.
		for i in range(_cmd_queue.size() - 1, -1, -1):
			var queued := _cmd_queue[i]
			if queued["path"] == "/voice/v1/tts/speak" \
					or queued.get("playback_interrupt", "") == path \
					or (mute and queued.get("tts_toggle", false)):
				_cmd_queue.remove_at(i)
	elif tts_toggle:
		# Keep the latest enable even under saturation, without bypassing a pending mute.
		for i in range(_cmd_queue.size() - 1, -1, -1):
			if _cmd_queue[i].get("tts_toggle", false):
				_cmd_queue.remove_at(i)
	if _cmd_queue.size() >= 32 and not input_mode and not path.begins_with("/voice/v1/ptt/") and not playback_interrupt and not tts_toggle:
		return
	var item := {
		"method": HTTPClient.METHOD_POST if method_str == "POST" else HTTPClient.METHOD_GET,
		"path": path,
		"body": JSON.stringify(payload),
		"capture_id": payload.get("capture_id", ""),
		"attempt": 0,
	}
	if tts_toggle:
		item["tts_preference_revision"] = _tts_preference_pending
	if path in ["/voice/v1/ptt/start", "/voice/v1/ptt/stop"]:
		item["ptt_connection"] = _playback_connection
	if tts_toggle or playback_interrupt or path == "/voice/v1/tts/speak":
		item["playback_connection"] = _playback_connection
	if tts_stop_seq > 0:
		item["tts_stop_seq"] = tts_stop_seq
	if input_mode:
		item["input_mode"] = payload["mode"]
		var pos := 0
		while pos < _cmd_queue.size() and _cmd_queue[pos].has("input_mode"):
			pos += 1
		_cmd_queue.insert(pos, item)
	elif playback_interrupt:
		item["playback_interrupt"] = path
		var pos := 0
		while pos < _cmd_queue.size() and (_is_scene_reset(_cmd_queue[pos]) or _cmd_queue[pos].has("playback_interrupt")):
			pos += 1
		_cmd_queue.insert(pos, item)
	elif tts_toggle:
		item["tts_toggle"] = true
		var pos := 0
		while pos < _cmd_queue.size() and (_is_scene_reset(_cmd_queue[pos]) or _cmd_queue[pos].has("playback_interrupt")):
			pos += 1
		_cmd_queue.insert(pos, item)
	else:
		_cmd_queue.append(item)
	_pump_cmd_queue()

func _pump_cmd_queue() -> void:
	if _cmd_busy or _cmd_queue.is_empty() or not is_inside_tree():
		return
	if Time.get_ticks_msec() < _cmd_retry_after_ms:
		return
	var item: Dictionary = _cmd_queue.pop_front()
	_cmd_busy = true
	_cmd_inflight = item
	_cmd_http.start(_get_voice_endpoint(), int(item["method"]), str(item["path"]), str(item["body"]), _on_cmd_completed)

func _on_cmd_completed(success: bool, code: int, body: PackedByteArray) -> void:
	_cmd_busy = false
	var item := _cmd_inflight
	_cmd_inflight = {}
	var connection := int(item.get("playback_connection", item.get("ptt_connection", _playback_connection)))
	if connection != _playback_connection:
		# Old replies cannot settle or disrupt replacement input or playback.
		_pump_cmd_queue()
		_trigger_status_poll()
		return
	var parsed: Variant = JSON.parse_string(body.get_string_from_utf8()) if success and code >= 200 and code < 300 else null
	if _is_scene_reset(item):
		var epoch: Variant = parsed.get("controller_epoch") if parsed is Dictionary else null
		if typeof(epoch) not in [TYPE_INT, TYPE_FLOAT] or epoch != _controller_epoch or parsed.get("ok") != true \
				or not _apply_vad_fence(parsed):
			# Never guess whether a lost POST was applied. Dropping the
			# controller revokes input; reconnect cannot silently rearm it.
			_poll_http.close()
			_poll_busy = false
			_mark_offline()
			_retire_controller()
	elif not parsed is Dictionary or not bool(parsed.get("ok", false)):
		_handle_failed_cmd(item)
	else:
		_cmd_retry_after_ms = 0
		if item.has("input_mode") and not _cmd_queue.any(_is_input_mode):
			_vad_revoking = false
			_apply_vad_fence(parsed)
		if item.get("path", "") == "/voice/v1/ptt/stop":
			var id := str(item.get("capture_id", ""))
			if _ptt_sessions.erase(id) and parsed.get("capture_id") == id:
				_dispatch_ptt_stop_reply(parsed)
	if _tts_preference_pending != 0 and item.get("tts_preference_revision", 0) == _tts_preference_pending:
		_tts_preference_pending = 0
		# Also fence polls launched after the tap but before its outcome.
		_tts_preference_revision += 1
	# A voice-offline transition clears display state, not proof the speaker stopped.
	if item.get("tts_stop_seq", 0) > 0 and item["tts_stop_seq"] == _tts_stop_seq:
		var outcome := "unknown"
		if parsed is Dictionary and parsed.get("ok") == true:
			outcome = "acknowledged"
		elif success and code >= 400 and code < 500 and code != 408:
			outcome = "rejected"
		elif parsed is Dictionary and parsed.get("ok") == false:
			outcome = "rejected"
		tts_stop_outcome_changed.emit(outcome)
	_pump_cmd_queue()
	_trigger_status_poll()

func _dispatch_ptt_stop_reply(reply: Dictionary) -> void:
	if not ptt_held and capture_mode == "push_to_talk":
		capturing = false
		capture_mode = "none"
	var text := str(reply.get("text", "")).strip_edges()
	if text.is_empty() or reply.get("event_seq") == null:
		return
	var ev_seq := int(reply["event_seq"])
	if ev_seq <= 0 or ev_seq <= _latest_seq or _fast_dispatched_seqs.has(ev_seq):
		return
	_fast_dispatched_seqs[ev_seq] = true
	if _fast_dispatched_seqs.size() > 32:
		_fast_dispatched_seqs.erase(_fast_dispatched_seqs.keys()[0])
	# Do not advance the poll cursor: earlier interruption events still need dispatch.
	dispatching_fast_ptt_commit = true
	utterance_committed.emit(text, "push_to_talk", str(reply.get("asr_engine", "")), bool(reply.get("barge_in_triggered", false)))
	dispatching_fast_ptt_commit = false

func _handle_failed_cmd(item: Dictionary) -> void:
	_mark_offline()
	var path := str(item.get("path", ""))
	if item.has("input_mode"):
		# Never follow an unconfirmed close with a queued automatic reopen.
		for i in range(_cmd_queue.size() - 1, -1, -1):
			if _cmd_queue[i].get("input_mode") in ["dual_active", "push_to_talk_only"]:
				_cmd_queue.remove_at(i)
	if path == "/voice/v1/ptt/cancel" or (item.get("input_mode") == "off" and not _cmd_queue.any(_is_input_mode)):
		var attempt := int(item.get("attempt", 0)) + 1
		if attempt <= 2:
			item["attempt"] = attempt
			_cmd_retry_after_ms = Time.get_ticks_msec() + 200 * attempt
			_cmd_queue.push_front(item)
	elif path == "/voice/v1/ptt/start" or path == "/voice/v1/ptt/stop":
		# A lost HTTP reply doesn't prove that the recording never started.
		if _ptt_sessions.has(item.get("capture_id", "")):
			cancel_push_to_talk()
