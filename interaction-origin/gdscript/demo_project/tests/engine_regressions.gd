extends SceneTree

class CaptureSdk extends G2AOriginSDK:
	var sent: Array[Dictionary] = []
	func _post_to_hub(operation: String, payload: Dictionary) -> void:
		sent.append({"operation": operation, "payload": payload.duplicate(true)})

class QuietDemo extends "res://scripts/main_scene.gd":
	func _ready() -> void:
		pass

var _failed := false
var _checks := 0

func _initialize() -> void:
	call_deferred("_run")

func _check(condition: bool, message: String) -> void:
	_checks += 1
	if not condition:
		_failed = true
		printerr("FAIL: " + message)

func _request(kind: String = "invoke") -> Dictionary:
	return {"slot_id": "slot-companion", "epoch": 1, "kind": kind, "execution_id": "exec-1", "method_id": "#01", "actor": "companion", "args": {"qty": 1}}

func _register(sdk: G2AOriginSDK, effect: Callable) -> void:
	sdk.bind_actor_subject("companion", sdk)
	sdk.register_capability({
		"method_id": "#01", "permitted_actors": ["companion"],
		"params_schema": G2AOriginSDK.schema_builder().integer_field("qty", true, true, 1, 3).build()
	}, effect)

func _run() -> void:
	for invalid in ['{"a":1,"a":2}', '{"a":1,"\\u0061":2}', '{"nested":{"a":1,"a":2}}', '{"a":NaN}', '{"a":1e400}', '{"a":1,}', '[1,]', '{"a":01}', '{"a":"\\ud800"}', '{"a":"\\udc00"}']:
		_check(not G2AStrictJson.parse(invalid)["ok"], "Strict JSON accepted " + invalid)
	_check(G2AStrictJson.parse('{"emoji":"\\ud83d\\ude00","a":[null,true,-2.5e-2]}')["ok"], "Strict JSON rejected valid UTF-8/escapes")
	_check(G2AJcs.canonicalize(1.000001) != "1", "Near-integer float was truncated")
	_check(G2AJcs.canonicalize(INF) == "", "Infinity was canonicalized")
	_check(G2AJcs.canonicalize({"x": NAN}) == "", "Nested NaN was canonicalized")
	_check(G2AJcs.compute_sha256("g2a.test", {"x": INF}) == "", "Invalid JSON produced a digest")
	var number_vectors := [
		["0000000000000000", "0"], ["8000000000000000", "0"],
		["0000000000000001", "5e-324"], ["8000000000000001", "-5e-324"],
		["7fefffffffffffff", "1.7976931348623157e+308"],
		["ffefffffffffffff", "-1.7976931348623157e+308"],
		["4340000000000000", "9007199254740992"],
		["c340000000000000", "-9007199254740992"],
		["4430000000000000", "295147905179352830000"],
		["44b52d02c7e14af5", "9.999999999999997e+22"],
		["44b52d02c7e14af6", "1e+23"],
		["44b52d02c7e14af7", "1.0000000000000001e+23"],
		["444b1ae4d6e2ef4e", "999999999999999700000"],
		["444b1ae4d6e2ef4f", "999999999999999900000"],
		["444b1ae4d6e2ef50", "1e+21"],
		["3eb0c6f7a0b5ed8c", "9.999999999999997e-7"],
		["3eb0c6f7a0b5ed8d", "0.000001"],
		["41b3de4355555553", "333333333.3333332"],
		["41b3de4355555554", "333333333.33333325"],
		["41b3de4355555555", "333333333.3333333"],
		["41b3de4355555556", "333333333.3333334"],
		["41b3de4355555557", "333333333.33333343"],
		["becbf647612f3696", "-0.0000033333333333333333"],
		["43143ff3c1cb0959", "1424953923781206.2"],
	]
	for vector in number_vectors:
		var encoded: PackedByteArray = vector[0].hex_decode()
		encoded.reverse()
		var actual := G2AJcs.canonicalize(encoded.decode_double(0))
		_check(actual == vector[1], "JCS binary64 " + vector[0] + ": " + actual + " != " + vector[1])
		var parsed_number := G2AStrictJson.parse(vector[1])
		_check(parsed_number["ok"] and parsed_number["data"] == encoded.decode_double(0), "Strict number parser did not round-trip " + vector[1])
	_check(G2AJcs.canonicalize(0.1) == "0.1", "JCS decimal fraction is not shortest")
	print("NUMBER_PROBE: ", JSON.stringify(0.1, "", true, true), " / ", String.num_scientific(0.1), " / ", str(1.000001), " / ", JSON.stringify(1e-7, "", true, true))

	var server := G2ALoopbackServer.new()
	server.shared_token = "secret"
	var start := "POST /g2a/v1/origin/execute HTTP/1.1\r\n"
	_check(server._authorized(start + "Authorization: Bearer secret"), "Exact authorization rejected")
	for headers in ["X-Test: Bearer secret", "Authorization: Bearer secret-suffix", "Authorization: Bearer secret\r\nAuthorization: Bearer secret", "X-Authorization: Bearer secret"]:
		_check(not server._authorized(start + headers), "Ambiguous authorization accepted")
	for headers in ["Content-Length: -1", "Content-Length: 1oops", "Content-Length: 1\r\nContent-Length: 1", "Content-Length: 1\r\nTransfer-Encoding: chunked", "Content-Length: 1\r\nAuthorization : Bearer secret"]:
		_check(server._parse_content_length(start + headers) == -1, "Ambiguous HTTP framing accepted")
	_check(server._parse_content_length(start + "Content-Length: 10") == 10, "Valid Content-Length rejected")
	server.free()

	var sdk := CaptureSdk.new()
	var effects := [0]
	_register(sdk, func(_actor, _subject, _args, _id):
		effects[0] += 1
		return G2AOriginSDK.immediate_succeeded()
	)
	var envelope := {"g2a_version": "0.0.1", "request_id": "request-1", "timestamp_ms": 1, "operation": "origin.execute", "payload": _request()}
	_check(G2ARequestValidation.envelope_error(envelope) == "", "Valid envelope rejected")
	envelope["g2a_version"] = "0.0.2"
	_check(G2ARequestValidation.envelope_error(envelope) != "", "Wrong wire version accepted")
	for field in ["slot_id", "kind"]:
		var request := _request()
		request[field] = "invalid"
		_check(sdk.validate_origin_execute(request) != "", "Invalid " + field + " accepted")
		sdk.handle_origin_execute(request)
	var stale := _request()
	stale["epoch"] = 2
	_check(sdk.validate_origin_execute(stale) == "stale_context", "Stale epoch was not rejected before acceptance")
	var unknown := _request()
	unknown["method_id"] = "#missing"
	_check(sdk.validate_origin_execute(unknown) == "invalid_arguments", "Unknown method was not rejected before acceptance")
	sdk.bind_actor_subject("player", sdk)
	var forbidden := _request()
	forbidden["actor"] = "player"
	_check(sdk.validate_origin_execute(forbidden) == "permission_denied", "Forbidden actor was not rejected before acceptance")
	for args in [{"qty": 1.5}, {"qty": 0}, {"qty": 4}, {"qty": true}, {"qty": 1, "extra": 2}, {}]:
		var request := _request()
		request["args"] = args
		_check(sdk.validate_origin_execute(request) != "", "Invalid schema arguments accepted")
		sdk.handle_origin_execute(request)
	_check(effects[0] == 0, "Rejected request executed an effect")
	var unknown_schema := _request()
	sdk._capabilities["#01"]["def"]["params_schema"]["oneOf"] = []
	_check(sdk.validate_origin_execute(unknown_schema) != "", "Unsupported schema constraint ignored")
	sdk._capabilities["#01"]["def"]["params_schema"].erase("oneOf")
	_check(sdk.handle_origin_execute(_request())["state"] == "succeeded" and effects[0] == 1, "Valid invocation failed")
	_check(sdk.handle_origin_execute(_request())["state"] == "succeeded" and effects[0] == 1, "Duplicate invocation repeated its effect")
	sdk.flush_dirty_sync()
	_check(sdk.sent.size() == 1 and sdk.sent[0]["payload"]["mode"] == "full", "Initial dirty sync was not full")
	sdk.free()

	var epoch_sdk := CaptureSdk.new()
	_register(epoch_sdk, func(_actor, _subject, _args, _id): return G2AOriginSDK.started_executing())
	epoch_sdk.handle_origin_execute(_request())
	epoch_sdk.advance_epoch()
	_check(epoch_sdk.sent.size() == 1, "Epoch cancellation emitted an intermediate sync")
	_check(epoch_sdk.sent[0]["payload"]["mode"] == "full" and epoch_sdk.sent[0]["payload"]["rev"] == 1 and epoch_sdk.sent[0]["payload"]["epoch"] == 2, "Epoch first frame was not full rev=1")
	_check(epoch_sdk.sent[0]["payload"]["settled_executions"].size() == 1, "Epoch cancellation lost settlement")
	epoch_sdk.free()

	var retry_sdk := G2AOriginSDK.new()
	var frame := {"g2a_version": "0.0.1", "request_id": "retry-1", "operation": "origin.sync", "payload": {"mode": "full", "settled_executions": [{"execution_id": "old", "state": "succeeded"}]}}
	retry_sdk._post_to_hub("origin.sync", frame["payload"])
	_check(retry_sdk._outbound_queue.size() == 1, "Submission before _ready lost the frame")
	retry_sdk._outbound_queue.clear()
	retry_sdk._inflight_env = frame
	retry_sdk._on_worker_completed(HTTPRequest.RESULT_CANT_CONNECT, 0, PackedStringArray(), PackedByteArray())
	_check(retry_sdk._outbound_queue.size() == 1 and retry_sdk._outbound_queue[0] == frame, "Failed sync or its settlement was dropped")
	retry_sdk._inflight_env = retry_sdk._outbound_queue.pop_front()
	retry_sdk._on_worker_completed(HTTPRequest.RESULT_SUCCESS, 200, PackedStringArray(), '{"acceptance":"not_accepted"}'.to_utf8_buffer())
	_check(retry_sdk._outbound_queue.size() == 1, "HTTP 200 rejection was treated as success")
	retry_sdk._inflight_env = retry_sdk._outbound_queue.pop_front()
	retry_sdk._on_worker_completed(HTTPRequest.RESULT_CANT_CONNECT, 0, PackedStringArray(), PackedByteArray())
	_check(retry_sdk._retry_paused, "Retry burst did not stop after three failures")
	retry_sdk.free()

	var event_sdk := G2AOriginSDK.new()
	event_sdk._inflight_env = {"request_id": "event-1", "operation": "origin.player_event", "payload": {"kind": "player_command"}}
	event_sdk._on_worker_completed(HTTPRequest.RESULT_CANT_CONNECT, 0, PackedStringArray(), PackedByteArray())
	event_sdk._resume_outbound()
	_check(event_sdk._delivery_needs_reconciliation and event_sdk._outbound_queue.size() == 1, "Uncertain player event was automatically replayed")
	event_sdk.resume_outbound_delivery(false)
	_check(not event_sdk._delivery_needs_reconciliation and event_sdk._outbound_queue.is_empty(), "Reconciled event could not be released")
	event_sdk.free()

	var immediate_sdk := G2AOriginSDK.new()
	var immediate_worker := HTTPRequest.new()
	immediate_sdk._http_worker = immediate_worker
	immediate_sdk._outbound_queue.append(frame)
	immediate_sdk._pump_outbound_queue()
	_check(immediate_sdk._outbound_queue.size() == 1 and not immediate_sdk._http_busy and immediate_sdk._inflight_env == null, "Immediate request() failure dropped the frame")
	immediate_worker.free()
	immediate_sdk._http_worker = null
	immediate_sdk.free()

	var recovery_sdk := CaptureSdk.new()
	recovery_sdk._inflight_env = {"request_id": "lost", "operation": "origin.sync", "payload": {"mode": "delta", "settled_executions": [{"execution_id": "a", "state": "succeeded"}]}}
	recovery_sdk._outbound_queue.append({"operation": "origin.sync", "payload": {"settled_executions": [{"execution_id": "b", "state": "cancelled"}]}})
	recovery_sdk._on_worker_completed(HTTPRequest.RESULT_SUCCESS, 409, PackedStringArray(), PackedByteArray())
	_check(recovery_sdk._outbound_queue.is_empty(), "Recovery retained stale dependent deltas")
	_check(recovery_sdk.sent.size() == 1 and recovery_sdk.sent[0]["payload"]["mode"] == "full" and recovery_sdk.sent[0]["payload"]["settled_executions"].size() == 2, "Recovery full lost queued settlements")
	recovery_sdk.free()

	var demo := QuietDemo.new()
	demo.origin_sdk.free()
	demo.origin_sdk = CaptureSdk.new()
	root.add_child(demo)
	_register(demo.origin_sdk, demo._effect_move_to)
	demo.origin_sdk.handle_origin_execute(_request())
	demo.origin_sdk.cancel_in_flight_step("exec-1")
	await create_timer(0.5).timeout
	_check(not demo.at_chest, "Cancelled demo timer changed the world")
	demo.origin_sdk.free()
	demo.loopback_srv.free()
	demo.free()
	print("GODOT_REGRESSIONS: ", _checks, " checks; ", "FAIL" if _failed else "PASS")
	quit(1 if _failed else 0)
