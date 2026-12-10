class_name MotVoiceCompanionController
extends Node
## In-game real-time Voice Mode controller connecting Godot/MiDot (`testbed_shell.gd`)
## to the local Rust Voice Sidecar (`mot-voiced` at `http://127.0.0.1:19450`).
## Supports simultaneous Dual-Active mic interaction out of the box:
##   1. Push-to-Talk (`按住说话`: hold `V` key or hold the in-game Mic button)
##   2. Hands-Free Auto-VAD (`自由麦自动收音`) with `<15ms` hardware Barge-In (`开口随时打断`)

signal status_updated(online: bool, summary: Dictionary)
signal partial_subtitle_changed(text: String, trigger_mode: String)
signal utterance_committed(text: String, trigger_mode: String, asr_engine: String, barge_in: bool)
signal barge_in_triggered(reason: String)
signal tts_speaking_changed(speaking: bool, text: String)

var voice_url: String = "http://127.0.0.1:19450"
var online: bool = false
var interaction_mode: String = "dual_active" # "dual_active" | "push_to_talk_only" | "off"
var hands_free_enabled: bool = true
var tts_enabled: bool = true
var tts_speaking: bool = false
var capturing: bool = false
var capture_mode: String = "none"
var mic_rms: float = 0.0
var mic_peak: float = 0.0
var active_asr_route: String = ""
var active_tts_route: String = ""
var ptt_held: bool = false

var _latest_seq: int = -1 # -1 means bootstrap cursor on first status response without replaying historical utterances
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
var _parsed_voice_url: String = ""
var _voice_endpoint: Array = []

func _ready() -> void:
	var env_voice := OS.get_environment("MOT_VOICE_URL").strip_edges()
	if env_voice != "":
		voice_url = env_voice.trim_suffix("/")

	_trigger_status_poll()

func _exit_tree() -> void:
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
	var interval := 0.0
	if not online or _latest_seq < 0:
		interval = 1.0
	elif capturing or ptt_held:
		interval = 0.070
	if not _poll_busy and _poll_accum >= interval:
		_trigger_status_poll()

func start_push_to_talk() -> void:
	if ptt_held:
		return
	ptt_held = true
	capturing = true
	capture_mode = "push_to_talk"
	_enqueue_cmd("POST", "/voice/v1/ptt/start", {})

func stop_push_to_talk() -> void:
	if not ptt_held:
		return
	ptt_held = false
	_enqueue_cmd("POST", "/voice/v1/ptt/stop", {})

func cancel_push_to_talk() -> void:
	if not ptt_held:
		return
	ptt_held = false
	_schedule_ptt_cancel()

func _schedule_ptt_cancel() -> void:
	if capture_mode == "push_to_talk":
		capturing = false
		capture_mode = "none"
	# Don't start a queued recording after losing focus, or commit a queued release.
	for i in range(_cmd_queue.size() - 1, -1, -1):
		if str(_cmd_queue[i]["path"]).begins_with("/voice/v1/ptt/"):
			_cmd_queue.remove_at(i)
	_cmd_queue.push_front({
		"method": HTTPClient.METHOD_POST,
		"path": "/voice/v1/ptt/cancel",
		"body": "{}",
		"attempt": 0,
	})
	_pump_cmd_queue()

func toggle_hands_free() -> void:
	var next_hf := not hands_free_enabled
	hands_free_enabled = next_hf
	_enqueue_cmd("POST", "/voice/v1/mode", {
		"mode": "dual_active" if next_hf else "push_to_talk_only",
		"hands_free_enabled": next_hf,
	})

func set_interaction_mode(mode_name: String) -> void:
	_enqueue_cmd("POST", "/voice/v1/mode", {
		"mode": mode_name,
	})

func toggle_tts() -> void:
	var next_tts := not tts_enabled
	tts_enabled = next_tts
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
	if not online:
		return
	_enqueue_cmd("POST", "/voice/v1/tts/stop", {})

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
	var wait_ms := 420 if online and _latest_seq >= 0 and not capturing and not ptt_held else 0
	var path := "/voice/v1/status?since_seq=%d&wait_ms=%d" % [query_seq, wait_ms]
	_poll_accum = 0.0
	_poll_busy = true
	_poll_http.start(_get_voice_endpoint(), HTTPClient.METHOD_GET, path, "", _on_poll_completed)

func _get_voice_endpoint() -> Array:
	if _parsed_voice_url != voice_url:
		_parsed_voice_url = voice_url
		_voice_endpoint = G2AOriginSDK._parse_origin_endpoint(voice_url)
	return _voice_endpoint

func _mark_offline() -> void:
	_fast_dispatched_seqs.clear()
	_poll_accum = 0.0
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
	if not success or code < 200 or code >= 300:
		_mark_offline()
		return

	var parsed: Variant = JSON.parse_string(body.get_string_from_utf8())
	if typeof(parsed) != TYPE_DICTIONARY:
		_mark_offline()
		return
	var data: Dictionary = parsed
	if not bool(data.get("ok", false)):
		_mark_offline()
		return

	var first_connect := (_latest_seq < 0)
	online = true
	interaction_mode = str(data.get("interaction_mode", "dual_active"))
	hands_free_enabled = bool(data.get("hands_free_enabled", true))
	tts_enabled = bool(data.get("tts_enabled", true))

	var new_speaking := bool(data.get("tts_speaking", false))
	if new_speaking != tts_speaking:
		tts_speaking = new_speaking
		tts_speaking_changed.emit(tts_speaking, str(data.get("last_tts_text", "")))

	capturing = bool(data.get("capturing", false)) or ptt_held
	capture_mode = "push_to_talk" if ptt_held else str(data.get("capture_mode", "none"))
	mic_rms = float(data.get("mic_rms", 0.0))
	mic_peak = float(data.get("mic_peak", 0.0))
	active_asr_route = str(data.get("active_asr_route", ""))
	active_tts_route = str(data.get("active_tts_route", ""))

	var server_seq := int(data.get("latest_seq", 0))
	if first_connect:
		# On initial connection, synchronize cursor to `latest_seq` without re-triggering stale utterances
		_latest_seq = server_seq
	else:
		# Handle `mot-voiced` daemon restart cleanly (if server_seq reset back below _latest_seq)
		if server_seq < _latest_seq:
			_fast_dispatched_seqs.clear()
			_latest_seq = server_seq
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

func _dispatch_voice_event(ev: Dictionary) -> void:
	var kind := str(ev.get("kind", ""))
	if kind == "barge_in":
		var seq := int(ev.get("seq", 0))
		for fast_seq in _fast_dispatched_seqs:
			if int(fast_seq) > seq:
				barge_in_precedes_fast_commit = true
				break
		barge_in_triggered.emit(str(ev.get("trigger_mode", "barge_in")))
		barge_in_precedes_fast_commit = false
	elif kind == "asr_partial":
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

func _enqueue_cmd(method_str: String, path: String, payload: Dictionary) -> void:
	if _cmd_queue.size() >= 32 and not path.begins_with("/voice/v1/ptt/"):
		return
	_cmd_queue.append({
		"method": HTTPClient.METHOD_POST if method_str == "POST" else HTTPClient.METHOD_GET,
		"path": path,
		"body": JSON.stringify(payload),
		"attempt": 0,
	})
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
	var parsed: Variant = JSON.parse_string(body.get_string_from_utf8()) if success and code >= 200 and code < 300 else null
	if not parsed is Dictionary or not bool(parsed.get("ok", false)):
		_handle_failed_cmd(item)
	else:
		_cmd_retry_after_ms = 0
		if item.get("path", "") == "/voice/v1/ptt/stop":
			_dispatch_ptt_stop_reply(parsed)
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
	if path == "/voice/v1/ptt/cancel":
		var attempt := int(item.get("attempt", 0)) + 1
		if attempt <= 2:
			item["attempt"] = attempt
			_cmd_retry_after_ms = Time.get_ticks_msec() + 200 * attempt
			_cmd_queue.push_front(item)
	elif path == "/voice/v1/ptt/start" or path == "/voice/v1/ptt/stop":
		# A lost HTTP reply doesn't prove that the recording never started.
		ptt_held = false
		_schedule_ptt_cancel()


## One in-flight request per socket; callbacks can queue the next request.
class VoiceHttpChannel:
	const MAX_BODY_BYTES := 2 * 1024 * 1024
	const MAX_PUMP_STEPS := 8
	const JSON_HEADERS := ["Content-Type: application/json; charset=utf-8"]

	var _http := HTTPClient.new()
	var _timeout_ms: int
	var _origin: Array = []
	var _endpoint: Array = []
	var _deadline_ms: int
	var _method: int
	var _path: String
	var _body: String
	var _completion: Callable
	var _pumping := false
	var _connect_pending := false
	var _reused := false
	var _request_sent := false
	var _response_code := 0
	var _response_length := -1
	var _response_chunked := false
	var _close_after_response := false
	var _response_body := PackedByteArray()

	func _init(timeout_ms: int) -> void:
		_timeout_ms = timeout_ms
		_http.blocking_mode_enabled = false

	func start(endpoint: Array, method: int, path: String, body: String, completion: Callable) -> void:
		_endpoint = endpoint
		_deadline_ms = Time.get_ticks_msec() + _timeout_ms
		_method = method
		_path = path
		_body = body
		_completion = completion
		_reused = not endpoint.is_empty() and _origin == endpoint.slice(0, 3) \
			and _http.get_status() == HTTPClient.STATUS_CONNECTED
		_connect_pending = not _reused
		_request_sent = false
		_response_code = 0
		_response_length = -1
		_response_chunked = false
		_close_after_response = false
		_response_body = PackedByteArray()
		pump()

	func close() -> void:
		_http.close()
		_completion = Callable()
		_response_body = PackedByteArray()

	func pump() -> void:
		if _pumping:
			return
		_pumping = true
		for _step in range(MAX_PUMP_STEPS):
			if not _completion.is_valid() or not _advance():
				break
		_pumping = false

	func _advance() -> bool:
		if Time.get_ticks_msec() >= _deadline_ms or _endpoint.is_empty():
			_finish(false)
			return true
		if _connect_pending:
			_connect_pending = false
			_http.close()
			_origin = _endpoint.slice(0, 3)
			var tls := TLSOptions.client() if _origin[0] == "https" else null
			if _http.connect_to_host(str(_origin[1]), int(_origin[2]), tls) != OK:
				_finish(false)
			return true

		var before := _http.get_status()
		# Read the body before polling for socket closure so buffered bytes are not lost.
		var poll_result := OK if before == HTTPClient.STATUS_BODY else _http.poll()
		var state := _http.get_status()
		if poll_result != OK or state == HTTPClient.STATUS_DISCONNECTED \
				or state == HTTPClient.STATUS_CONNECTION_ERROR:
			_handle_disconnect()
			return true
		if not _request_sent and state == HTTPClient.STATUS_CONNECTED:
			_send()
			return true
		if _request_sent and _response_code == 0 and _http.has_response():
			_response_code = _http.get_response_code()
			_response_length = _http.get_response_body_length()
			_response_chunked = _http.is_response_chunked()
			if _response_length > MAX_BODY_BYTES:
				_finish(false)
				return true
			for header in _http.get_response_headers():
				if header.to_lower().begins_with("connection:"):
					for token in header.substr(11).split(","):
						_close_after_response = _close_after_response or token.strip_edges().to_lower() == "close"

		if state == HTTPClient.STATUS_BODY:
			var chunk := _http.read_response_body_chunk()
			if _response_body.size() + chunk.size() > MAX_BODY_BYTES:
				_finish(false)
				return true
			_response_body.append_array(chunk)
			state = _http.get_status()
			if state == HTTPClient.STATUS_BODY:
				return not chunk.is_empty()
		if _response_code != 0:
			var complete := state == HTTPClient.STATUS_CONNECTED or (state == HTTPClient.STATUS_DISCONNECTED \
				and _close_after_response and not _response_chunked)
			_finish(complete and (_response_length < 0 or _response_length == _response_body.size()))
			return true
		return before != state

	func _send() -> void:
		if not _reused:
			var stream := _http.get_connection()
			if stream is StreamPeerTLS:
				stream = stream.get_stream()
			if stream is StreamPeerTCP:
				stream.set_no_delay(true)
		var headers := PackedStringArray(JSON_HEADERS) if _method == HTTPClient.METHOD_POST else PackedStringArray()
		# request() may have written bytes even if it returns an error.
		_request_sent = true
		if _http.request(_method, str(_endpoint[3]) + _path, headers, _body) != OK:
			_handle_disconnect()

	func _handle_disconnect() -> void:
		# A lost reply is not proof that a mutating command was never applied.
		if _reused and _response_code == 0 and (_method == HTTPClient.METHOD_GET or not _request_sent):
			_reused = false
			_request_sent = false
			_connect_pending = true
		else:
			_finish(false)

	func _finish(success: bool) -> void:
		var callback := _completion
		var code := _response_code
		var body := _response_body if success else PackedByteArray()
		if not success or _close_after_response:
			_http.close()
		_completion = Callable()
		_response_body = PackedByteArray()
		callback.call(success, code, body)
