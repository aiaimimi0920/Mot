class_name G2ALoopbackServer
extends Node
## Embedded Godot 4.x loopback HTTP/1.1 Keep-Alive listener receiving Hub -> Origin `origin.execute` requests via TCPServer.
## Buffers accepted StreamPeerTCP connections across frames via raw byte framing and reuses persistent sockets across multi-step queues.

const MAX_HEADER_BYTES := 64 * 1024
const MAX_REQUEST_BYTES := 4 * 1024 * 1024
const PEER_IDLE_TIMEOUT_MS := 60000

@export var origin_sdk: G2AOriginSDK
@export var listen_port: int = 0
@export var shared_token: String = ""

var _server := TCPServer.new()
var _bound_port: int = 0
var _active_peers: Array[Dictionary] = []

func start_listener() -> String:
	var err := _server.listen(listen_port, "127.0.0.1")
	if err != OK:
		push_error("G2ALoopbackServer failed to listen on 127.0.0.1: %d" % err)
		return ""
	_bound_port = _server.get_local_port()
	return "http://127.0.0.1:%d/g2a/v1/origin/execute" % _bound_port

func stop_listener() -> void:
	for entry in _active_peers:
		var p: StreamPeerTCP = entry["peer"]
		p.disconnect_from_host()
	_active_peers.clear()
	if _server.is_listening():
		_server.stop()

func _process(_delta: float) -> void:
	if not _server.is_listening() or origin_sdk == null:
		return
	var now_ms := Time.get_ticks_msec()
	while _server.is_connection_available():
		var peer := _server.take_connection()
		if peer != null:
			_enable_peer_no_delay(peer)
			_active_peers.append({"peer": peer, "buf": PackedByteArray(), "last_active_ms": now_ms})

	var idx := _active_peers.size() - 1
	while idx >= 0:
		var entry: Dictionary = _active_peers[idx]
		if _pump_peer(entry, now_ms):
			_active_peers.remove_at(idx)
		idx -= 1

func _enable_peer_no_delay(peer: StreamPeerTCP) -> void:
	peer.set_no_delay(true)

func _find_header_end(buf: PackedByteArray) -> int:
	var limit := buf.size() - 4
	for i in range(limit + 1):
		if buf[i] == 0x0D and buf[i + 1] == 0x0A and buf[i + 2] == 0x0D and buf[i + 3] == 0x0A:
			return i
	return -1

func _pump_peer(entry: Dictionary, now_ms: int) -> bool:
	var peer: StreamPeerTCP = entry["peer"]
	peer.poll()
	var status := peer.get_status()
	if status == StreamPeerTCP.STATUS_NONE or status == StreamPeerTCP.STATUS_ERROR:
		return true
	if now_ms - int(entry["last_active_ms"]) > PEER_IDLE_TIMEOUT_MS:
		peer.disconnect_from_host()
		return true

	var avail := peer.get_available_bytes()
	if avail > 0:
		var chunk_res := peer.get_partial_data(avail)
		if chunk_res[0] == OK:
			var buf: PackedByteArray = entry["buf"]
			buf.append_array(chunk_res[1])
			if buf.size() > MAX_HEADER_BYTES + MAX_REQUEST_BYTES:
				peer.disconnect_from_host()
				return true
			entry["buf"] = buf
			entry["last_active_ms"] = now_ms

	while true:
		var cur_buf: PackedByteArray = entry["buf"]
		if cur_buf.size() < 4:
			return false
		var hdr_end := _find_header_end(cur_buf)
		if hdr_end < 0:
			if cur_buf.size() > MAX_HEADER_BYTES:
				peer.disconnect_from_host()
				return true
			return false

		var header_block := cur_buf.slice(0, hdr_end).get_string_from_ascii()
		var header_byte_len := hdr_end + 4
		if header_byte_len > MAX_HEADER_BYTES:
			_write_reply(peer, 431, "", "not_accepted", null, {"code": "invalid_request", "http_status": 431, "message": "Oversized HTTP headers"}, true)
			return true
		var expected_len := _parse_content_length(header_block)
		if expected_len < 0 or expected_len > MAX_REQUEST_BYTES:
			_write_reply(peer, 413, "", "not_accepted", null, {"code": "invalid_request", "http_status": 413, "message": "Invalid or oversized Content-Length"}, true)
			return true
		if cur_buf.size() < header_byte_len + expected_len:
			return false

		var body_bytes := cur_buf.slice(header_byte_len, header_byte_len + expected_len)
		var body_text := body_bytes.get_string_from_utf8()
		if body_text.to_utf8_buffer() != body_bytes:
			_write_reply(peer, 400, "", "not_accepted", null, {"code": "invalid_request", "http_status": 400, "message": "Invalid UTF-8"}, true)
			return true
		entry["buf"] = cur_buf.slice(header_byte_len + expected_len)
		entry["last_active_ms"] = now_ms
		var want_close := false
		for value in _header_values(header_block, "connection"):
			for token in value.to_lower().split(","):
				want_close = want_close or token.strip_edges() == "close"
		_dispatch_http_request(peer, header_block, body_text, want_close)
		if want_close:
			return true

	return false

func _parse_content_length(header_block: String) -> int:
	if not _valid_header_fields(header_block):
		return -1
	var values := _header_values(header_block, "content-length")
	if values.size() != 1 or not _header_values(header_block, "transfer-encoding").is_empty():
		return -1
	var value: String = values[0]
	if value.is_empty() or value.length() > 8:
		return -1
	for c in value:
		if c not in "0123456789":
			return -1
	return value.to_int()

func _valid_header_fields(header_block: String) -> bool:
	var lines := header_block.split("\r\n")
	for index in range(1, lines.size()):
		var line: String = lines[index]
		var colon := line.find(":")
		if colon <= 0:
			return false
		for c in line.substr(0, colon):
			if c not in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!#$%&'*+-.^_`|~":
				return false
		for i in range(colon + 1, line.length()):
			var code := line.unicode_at(i)
			if (code < 0x20 and code != 0x09) or code == 0x7F:
				return false
	return true

func _header_values(header_block: String, name: String) -> Array[String]:
	var values: Array[String] = []
	var lines := header_block.split("\r\n")
	for index in range(1, lines.size()):
		var line: String = lines[index]
		var colon := line.find(":")
		if colon > 0 and line.substr(0, colon).to_lower() == name:
			values.append(line.substr(colon + 1).strip_edges())
	return values

func _authorized(header_block: String) -> bool:
	var values := _header_values(header_block, "authorization")
	if shared_token == "":
		return values.size() <= 1
	return values.size() == 1 and values[0] == "Bearer " + shared_token

func _dispatch_http_request(peer: StreamPeerTCP, header_block: String, body_text: String, close_conn: bool) -> void:
	if header_block.get_slice("\r\n", 0) != "POST /g2a/v1/origin/execute HTTP/1.1":
		_write_reply(peer, 400, "", "not_accepted", null, {"code": "invalid_request", "http_status": 400, "message": "Invalid HTTP method or path"}, close_conn)
		return
	if not _authorized(header_block):
		_write_reply(peer, 401, "", "not_accepted", null, {"code": "unauthenticated", "http_status": 401, "message": "Invalid Origin token"}, close_conn)
		return

	var strict := G2AStrictJson.parse(body_text)
	var parsed: Variant = strict["data"]
	var validation_error := G2ARequestValidation.envelope_error(parsed) if strict["ok"] else str(strict["error"])
	var error_code := "invalid_request"
	var error_status := 400
	if validation_error == "":
		validation_error = origin_sdk.validate_origin_execute(parsed["payload"])
		error_code = validation_error if validation_error in ["permission_denied", "stale_context"] else "invalid_arguments"
		if error_code == "permission_denied":
			error_status = 403
		elif error_code == "stale_context":
			error_status = 409
	if validation_error != "":
		var rejected_id: String = parsed.get("request_id", "") if typeof(parsed) == TYPE_DICTIONARY and typeof(parsed.get("request_id")) == TYPE_STRING else ""
		_write_reply(peer, error_status, rejected_id, "not_accepted", null, {"code": error_code, "http_status": error_status, "message": validation_error}, close_conn)
		return

	var req_id: String = str(parsed.get("request_id", ""))
	var exec_reply := origin_sdk.handle_origin_execute(parsed.get("payload", {}))
	_write_reply(peer, 200, req_id, "accepted", exec_reply, null, close_conn)

func _write_reply(peer: StreamPeerTCP, status: int, req_id: String, acceptance: String, result: Variant, err_obj: Variant, close_conn: bool) -> void:
	var env := {
		"g2a_version": G2AOriginSDK.G2A_WIRE_VERSION,
		"request_id": req_id,
		"timestamp_ms": int(Time.get_unix_time_from_system() * 1000.0),
		"acceptance": acceptance,
		"result": result,
		"error": err_obj,
	}
	var body_bytes := JSON.stringify(env, "", true, true).to_utf8_buffer()
	var reason := "OK" if status == 200 else "Error"
	var conn_hdr := "close" if close_conn else "keep-alive"
	var head := "HTTP/1.1 %d %s\r\nContent-Type: application/json\r\nContent-Length: %d\r\nConnection: %s\r\n\r\n" % [status, reason, body_bytes.size(), conn_hdr]
	var packet := head.to_ascii_buffer()
	packet.append_array(body_bytes)
	peer.put_data(packet)
	if close_conn:
		peer.disconnect_from_host()
