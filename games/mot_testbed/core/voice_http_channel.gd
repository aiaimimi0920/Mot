## One in-flight request per socket; callbacks can queue the next request.
extends RefCounted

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
	headers.append("Authorization: Bearer " + str(_endpoint[4]))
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
