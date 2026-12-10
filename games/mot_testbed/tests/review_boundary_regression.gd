extends SceneTree

const Shell = preload("res://core/testbed_shell.gd")
var _failures: int = 0
var _calls: int = 0
var _cancels: int = 0

func _init() -> void:
	_run_tests.call_deferred()

func _run_tests() -> void:
	_test_voice_boundary()
	_test_origin_boundary()
	_test_sustained_step_sync_coalescing()
	_test_strict_json_and_jcs()
	_test_sync_validation()
	_test_voice_visual_cache()
	await _test_origin_keep_alive()
	await _test_loopback_reply_keep_alive()
	await _test_voice_keep_alive()
	if _failures == 0:
		print("MOT_REVIEW_BOUNDARY_PASS focus, queued PTT, cancel ledger, resync order, audio clear")
		print("MOT_PERF4_BOUNDARY_PASS JSON/JCS parity, fail-closed sync, cached UI transitions")
		print("MOT_KEEP_ALIVE_BOUNDARY_PASS origin framing, independent voice channels, GET recovery, POST no replay")
	quit(0 if _failures == 0 else 1)

func _check(condition: bool, detail: String) -> void:
	if not condition:
		_failures += 1
		push_error(detail)

func _test_origin_keep_alive() -> void:
	_check(G2AOriginSDK._parse_origin_endpoint("https://[::1]:9443/base/") == ["https", "::1", 9443, "/base"],
		"HTTPS endpoint parser lost IPv6, port or path")
	_check(G2AOriginSDK._parse_origin_endpoint("http://user@localhost").is_empty(), "URL userinfo must be rejected")
	var server := TCPServer.new()
	if server.listen(0, "127.0.0.1") != OK:
		_check(false, "could not start loopback origin fixture")
		return
	var sdk := G2AOriginSDK.new()
	sdk.hub_origin_url = "http://127.0.0.1:%d/prefix/" % server.get_local_port()
	# Only test the fixture traffic; do not enqueue a presence event on removal.
	sdk.sync_enabled = false
	var outcomes: Array[String] = []
	sdk.outbound_accepted.connect(func(operation, _id, _payload): outcomes.append(operation))
	sdk.outbound_outcome_unknown.connect(func(operation, _id): outcomes.append("unknown:" + operation))
	root.add_child(sdk)
	sdk._post_to_hub("origin.capabilities", {})
	sdk._post_to_hub("origin.sync", {})

	var accepted_sockets := 0
	var requests := 0
	var peer: StreamPeerTCP = null
	var buffered := ""
	var deadline := Time.get_ticks_msec() + 2500
	while Time.get_ticks_msec() < deadline and outcomes.size() < 4:
		if peer == null and server.is_connection_available():
			peer = server.take_connection()
			accepted_sockets += 1
		if peer != null:
			peer.poll()
			var available := peer.get_available_bytes()
			if available > 0:
				buffered += peer.get_utf8_string(available)
			var header_end := buffered.find("\r\n\r\n")
			if header_end >= 0:
				var size := -1
				for line in buffered.left(header_end).split("\r\n"):
					if line.to_lower().begins_with("content-length:"):
						size = line.substr(15).strip_edges().to_int()
				if size >= 0 and buffered.length() >= header_end + 4 + size:
					_check(buffered.begins_with("POST /prefix/g2a/v1/origin HTTP/1.1"),
						"persistent client changed the URL path")
					var env: Dictionary = JSON.parse_string(buffered.substr(header_end + 4, size))
					buffered = buffered.substr(header_end + 4 + size)
					requests += 1
					if requests == 4:
						# Discard the response only after the player event reached the peer.
						peer.disconnect_from_host()
						peer = null
					else:
						var response := JSON.stringify({
							"g2a_version": "0.0.1", "request_id": env["request_id"],
							"acceptance": "accepted", "error": null,
						})
						peer.put_data(("HTTP/1.1 200 OK\r\nContent-Length: %d\r\n\r\n%s" % [
							response.length(), response]).to_utf8_buffer())
		if outcomes.size() == 2 and requests == 2 and peer != null:
			_check(accepted_sockets == 1, "successive origin requests did not reuse one socket")
			# Close an idle socket without sending a Connection: close header.
			peer.disconnect_from_host()
			peer = null
			sdk._post_to_hub("origin.cold_sync", {})
		if outcomes.size() == 3 and requests == 3 and not sdk._http_busy:
			sdk._post_to_hub("origin.player_event", {})
		await process_frame
	_check(outcomes == ["origin.capabilities", "origin.sync", "origin.cold_sync", "unknown:origin.player_event"]
		and requests == 4 and accepted_sockets == 2 and sdk._delivery_needs_reconciliation,
		"keep-alive/reconnect/reconciliation mismatch: %s (%d requests, %d sockets)" % [str(outcomes), requests, accepted_sockets])
	sdk.free()
	server.stop()

class ObservedLoopback extends G2ALoopbackServer:
	var configured_peers: Array[StreamPeerTCP] = []

	func _enable_peer_no_delay(peer: StreamPeerTCP) -> void:
		super._enable_peer_no_delay(peer)
		configured_peers.append(peer)

func _wait_for_fixture(condition: Callable) -> bool:
	var deadline := Time.get_ticks_msec() + 2500
	while not condition.call():
		if Time.get_ticks_msec() >= deadline:
			return false
		await process_frame
	return true

func _test_loopback_reply_keep_alive() -> void:
	var sdk := G2AOriginSDK.new()
	sdk.slot_id = "fixture"
	var listener := ObservedLoopback.new()
	listener.origin_sdk = sdk
	root.add_child(listener)
	var peer := StreamPeerTCP.new()
	if listener.start_listener().is_empty() or peer.connect_to_host("127.0.0.1", listener._bound_port) != OK:
		_check(false, "could not start origin.execute loopback fixture")
	else:
		var connected := await _wait_for_fixture(func():
			peer.poll()
			return peer.get_status() == StreamPeerTCP.STATUS_CONNECTED)
		_check(connected, "origin.execute fixture could not connect")
		if connected:
			for request_id in ["first", "second"]:
				var body := JSON.stringify({
					"g2a_version": G2AOriginSDK.G2A_WIRE_VERSION, "request_id": request_id,
					"timestamp_ms": 0, "operation": "origin.execute",
					"payload": {"slot_id": "fixture", "epoch": 1, "execution_id": request_id,
						"kind": "deliver_chat", "args": {"audience": "player_only", "text": "收到", "ai_provenance": true}},
				}).to_utf8_buffer()
				var packet := ("POST /g2a/v1/origin/execute HTTP/1.1\r\nHost: localhost\r\nContent-Length: %d\r\n\r\n" % body.size()).to_ascii_buffer()
				packet.append_array(body)
				if peer.put_data(packet) != OK:
					_check(false, "could not send sequential origin.execute request")
					break
				var reply := await _read_loopback_reply(peer, listener)
				var result: Variant = reply.get("result")
				_check(reply.get("request_id") == request_id and reply.get("acceptance") == "accepted"
					and result is Dictionary and result.get("state") == "succeeded", "invalid origin.execute reply: " + str(reply))
		_check(listener.configured_peers.size() == 1 and listener._active_peers.size() == 1
			and listener.configured_peers[0] == listener._active_peers[0]["peer"],
			"TCP_NODELAY setup did not run exactly once for the retained peer")
	peer.disconnect_from_host()
	listener.stop_listener()
	listener.free()
	sdk.free()

func _read_loopback_reply(peer: StreamPeerTCP, listener: G2ALoopbackServer) -> Dictionary:
	var buf := PackedByteArray()
	var deadline := Time.get_ticks_msec() + 2500
	while Time.get_ticks_msec() < deadline:
		peer.poll()
		if peer.get_available_bytes() > 0:
			var data := peer.get_partial_data(peer.get_available_bytes())
			if data[0] != OK:
				break
			buf.append_array(data[1])
			var end := listener._find_header_end(buf)
			if end >= 0:
				var head := buf.slice(0, end).get_string_from_ascii()
				var length := listener._parse_content_length(head)
				if length >= 0 and buf.size() >= end + 4 + length:
					_check(head.begins_with("HTTP/1.1 200 OK\r\n") and head.contains("\r\nConnection: keep-alive")
						and buf.size() == end + 4 + length, "origin.execute response framing changed")
					var reply: Variant = JSON.parse_string(buf.slice(end + 4, end + 4 + length).get_string_from_utf8())
					return reply if reply is Dictionary else {}
		await process_frame
	return {}

class FixtureVoiceController extends MotVoiceCompanionController:
	func _ready() -> void:
		_trigger_status_poll()

class VoiceLoopbackFixture extends G2ALoopbackServer:
	var status_peers: Array[StreamPeerTCP] = []
	var command_peers: Array[StreamPeerTCP] = []
	var command_paths: Array[String] = []
	var drop_next_stop := false

	func _parse_content_length(header_block: String) -> int:
		return 0 if header_block.begins_with("GET ") else super._parse_content_length(header_block)

	func _dispatch_http_request(peer: StreamPeerTCP, header_block: String, _body_text: String, _close_conn: bool) -> void:
		var request_line := header_block.get_slice("\r\n", 0)
		var path := request_line.get_slice(" ", 1)
		var reply := {"ok": true}
		if request_line.begins_with("GET "):
			status_peers.append(peer)
			# Leave the third poll parked until the test drops this reused connection.
			if status_peers.size() == 3 or status_peers.size() > 4:
				return
			reply["latest_seq"] = 0
			if status_peers.size() == 4:
				reply["latest_seq"] = 2
				reply["events"] = [{"seq": 1, "kind": "barge_in"}, {"seq": 2, "kind": "asr_final", "text": "已识别"}]
		else:
			command_paths.append(path)
			command_peers.append(peer)
			if path.ends_with("/ptt/stop"):
				if drop_next_stop:
					drop_next_stop = false
					peer.disconnect_from_host()
					return
				reply.merge({"text": "已识别", "event_seq": 2, "asr_engine": "fixture", "barge_in_triggered": true})
		var packet := JSON.stringify(reply).to_utf8_buffer()
		var response := ("HTTP/1.1 200 OK\r\nContent-Length: %d\r\nConnection: keep-alive\r\n\r\n" % packet.size()).to_ascii_buffer()
		response.append_array(packet)
		peer.put_data(response)

func _test_voice_keep_alive() -> void:
	var listener := VoiceLoopbackFixture.new()
	listener.origin_sdk = G2AOriginSDK.new()
	root.add_child(listener)
	if listener.start_listener().is_empty():
		_check(false, "could not start voice loopback fixture")
	else:
		var ctrl := FixtureVoiceController.new()
		ctrl.voice_url = "http://127.0.0.1:%d/prefix/" % listener._bound_port
		var commits: Array = []
		var barge_ins: Array[bool] = []
		ctrl.utterance_committed.connect(func(text, mode, engine, barged):
			commits.append([text, mode, engine, barged, ctrl.dispatching_fast_ptt_commit]))
		ctrl.barge_in_triggered.connect(func(_reason): barge_ins.append(ctrl.barge_in_precedes_fast_commit))
		root.add_child(ctrl)
		var parked := await _wait_for_fixture(func(): return listener.status_peers.size() == 3)
		_check(parked, "voice status did not start an independent long poll")
		if parked:
			_check(listener.status_peers[0] == listener.status_peers[1] and listener.status_peers[1] == listener.status_peers[2],
				"voice status did not reuse its TCP connection")
			ctrl.start_push_to_talk()
			ctrl.stop_push_to_talk()
			var fast := await _wait_for_fixture(func(): return not commits.is_empty())
			_check(fast and commits == [["已识别", "push_to_talk", "fixture", true, true]]
				and ctrl._poll_busy and ctrl._latest_seq == 0, "parked status blocked fast PTT commit or advanced its cursor")
			_check(listener.command_peers.size() == 2 and listener.command_peers[0] == listener.command_peers[1]
				and listener.command_peers[0] != listener.status_peers[2], "voice commands did not reuse an independent TCP connection")
			listener.status_peers[2].disconnect_from_host()
			var recovered := await _wait_for_fixture(func(): return ctrl._latest_seq == 2)
			_check(recovered and listener.status_peers[3] != listener.status_peers[2]
				and commits.size() == 1 and barge_ins == [true], "lost GET reply did not reconnect or replay-safe event dispatch changed")

			listener.drop_next_stop = true
			ctrl.start_push_to_talk()
			_check(ctrl._cmd_http._request_sent and ctrl._cmd_http._reused,
				"reused command socket did not send on the initiating frame")
			ctrl.stop_push_to_talk()
			var cancelled := await _wait_for_fixture(func():
				return listener.command_paths.has("/prefix/voice/v1/ptt/cancel") and not ctrl._cmd_busy)
			_check(cancelled and listener.command_paths == [
				"/prefix/voice/v1/ptt/start", "/prefix/voice/v1/ptt/stop",
				"/prefix/voice/v1/ptt/start", "/prefix/voice/v1/ptt/stop", "/prefix/voice/v1/ptt/cancel",
			] and listener.command_peers[3] != listener.command_peers[4], "lost POST reply replayed a mutation or failed to cancel")
		ctrl.free()
	listener.stop_listener()
	listener.origin_sdk.free()
	listener.free()

func _test_voice_boundary() -> void:
	var shell := Shell.new()
	var ctrl := MotVoiceCompanionController.new()
	shell.voice_ctrl = ctrl
	shell._key_v_ptt_active = true
	ctrl.start_push_to_talk()
	shell.notification(Node.NOTIFICATION_WM_WINDOW_FOCUS_OUT)
	_check(not shell._key_v_ptt_active and not ctrl.ptt_held and not ctrl.capturing, "PTT retained after focus loss")
	_check(ctrl._cmd_queue.size() == 1 and ctrl._cmd_queue[0]["path"] == "/voice/v1/ptt/cancel", "stale start was not replaced by cancel")
	var cancel: Dictionary = ctrl._cmd_queue.pop_front()
	ctrl._handle_failed_cmd(cancel)
	_check(ctrl._cmd_queue.size() == 1 and ctrl._cmd_queue[0]["attempt"] == 1, "failed cancel not queued for bounded retry")
	ctrl.free()
	shell.free()

func _test_origin_boundary() -> void:
	var sdk := G2AOriginSDK.new()
	sdk.slot_id = "fixture"
	sdk.bind_actor_subject("player", sdk)
	sdk.register_capability({"method_id": "test.action", "permitted_actors": ["player"], "params_schema": {}},
		func(_actor, _subject, _args, execution_id):
			_calls += 1
			sdk.cancel_in_flight_step(execution_id)
			return G2AOriginSDK.started_executing(func(): _cancels += 1))
	var req := {"execution_id": "before", "slot_id": "fixture", "epoch": 1, "args": {}, "kind": "cancel"}
	_check(sdk.handle_origin_execute(req)["state"] == "cancelled", "early cancel not acknowledged")
	req["kind"] = "invoke"
	req["actor"] = "player"
	req["method_id"] = "test.action"
	_check(sdk.handle_origin_execute(req)["state"] == "cancelled" and _calls == 0, "delayed invoke crossed early cancel")
	req["execution_id"] = "reentrant"
	_check(sdk.handle_origin_execute(req)["state"] == "cancelled" and _calls == 1 and _cancels == 1, "callback resurrected a cancelled execution")
	sdk._outbound_queue.clear()
	sdk._last_cap_payload = {"slot_id": "fixture"}
	sdk.bind_cold_catalog_module("catalog", "Catalog", "", [], func(): return [{"id": "entry"}])
	sdk._post_to_hub("origin.cold_sync", {"slot_id": "fixture", "epoch": 1, "mode": "upsert"})
	sdk._post_to_hub("origin.player_event", {"slot_id": "fixture", "kind": "player_command"})
	sdk._recover_baseline([])
	var operations := sdk._outbound_queue.map(func(env): return env["operation"])
	_check(operations == ["origin.capabilities", "origin.cold_sync", "origin.sync", "origin.player_event"],
		"recovery must restore capabilities/cold/full before retained events, got " + str(operations))
	sdk._outbound_queue.clear()
	sdk.attach_audio_segment({"modality": "voice"})
	sdk.report_player_command("spoken")
	sdk.attach_audio_segment({})
	sdk.report_player_command("typed")
	var frames := sdk._outbound_queue.filter(func(env): return env["operation"] == "origin.sync")
	_check(frames.size() == 2 and frames[0]["payload"]["audio_ref"] == {"modality": "voice"}
		and frames[1]["payload"].has("audio_ref") and frames[1]["payload"]["audio_ref"] == {},
		"typed command must explicitly clear an attached voice reference")
	sdk.free()

func _test_strict_json_and_jcs() -> void:
	for invalid in ["01", "-01", "+1", ".1", "1.", "1e", "1e+-1", "1e9999", "[00]", "1\u00a0",
		"{\"a\":1,\"\\u0061\":2}", "\"\\uD800\"", "\"\\uDC00\"", "\"bad\nline\""]:
		_check(not G2AStrictJson.parse(invalid)["ok"], "strict parser accepted " + invalid)
	var parsed := G2AStrictJson.parse(" \t\r\n[-12,0,1.25,1E+2,\"中文\",\"\\uD83E\\uDDED\",\"a\\\\b\\n\"]")
	_check(parsed["ok"] and parsed["data"] == [-12.0, 0.0, 1.25, 100.0, "中文", "🧭", "a\\b\n"],
		"strict parser changed number or escape semantics")
	var value := {"\uE000": "BMP", "🧭": "guide", "a": "\"\t\\\n中文", "b": -0.0}
	var expected := "{\"a\":\"\\\"\\t\\\\\\n中文\",\"b\":0,\"🧭\":\"guide\",\"\uE000\":\"BMP\"}"
	_check(G2AJcs.canonicalize(value) == expected, "JCS ordering or escaping changed")
	var hasher := HashingContext.new()
	hasher.start(HashingContext.HASH_SHA256)
	hasher.update("fixture".to_utf8_buffer())
	hasher.update(PackedByteArray([0]))
	hasher.update(expected.to_utf8_buffer())
	_check(G2AJcs.compute_sha256("fixture", value) == "sha256:" + hasher.finish().hex_encode(), "JCS digest changed")
	_check(G2AStrictJson.is_json_value(&"文本") and G2AJcs.canonicalize(&"文本") == "\"文本\"", "StringName values no longer round-trip")
	for invalid in [[NAN], [INF], {"bad": 9007199254740992}, {42: "非字符串键"}, [Vector2.ZERO]]:
		_check(G2AJcs.canonicalize(invalid).is_empty(), "JCS accepted an invalid subtree")
	var nesting: Variant = 42
	for _i in range(64):
		nesting = [nesting]
	_check(not G2AJcs.canonicalize(nesting).is_empty() and G2AJcs.canonicalize([nesting]).is_empty(),
		"JCS depth limit changed")

func _test_sync_validation() -> void:
	var sdk := G2AOriginSDK.new()
	var brief := {"state": ["original"]}
	var target := {"target_id": "bench", "label": "original"}
	var grant := {"method_id": "fixture.move", "actor": "player", "targets": [target]}
	sdk.bind_state_module("sample", func(): return brief, func(): return [grant])
	sdk.flush_full_sync()
	_check(sdk.current_rev == 1 and sdk._outbound_queue.size() == 1, "full sync did not establish baseline")
	sdk._outbound_queue.clear()
	sdk._pending_settled.append({"execution_id": "retained", "state": "succeeded"})
	sdk.attach_extension_data("example", {"invalid": INF})
	_check(not sdk.flush_dirty_sync() and sdk.current_rev == 1 and sdk._pending_settled.size() == 1,
		"invalid extension advanced delta or lost settlements")
	sdk.attach_extension_data("example", {"valid": true})
	target["label"] = NAN
	sdk.flush_full_sync()
	_check(sdk.current_rev == 1 and sdk._outbound_queue.is_empty() and sdk._pending_settled.size() == 1,
		"invalid grant advanced full sync or lost settlements")
	target["label"] = "queued target"
	var nesting: Variant = 0
	for _i in range(64):
		nesting = [nesting]
	brief["nested"] = nesting
	_check(not sdk.flush_dirty_sync() and sdk.current_rev == 1 and sdk._outbound_queue.is_empty(),
		"sync accepted a subtree at invalid wire depth")
	brief.erase("nested")
	_check(sdk.flush_dirty_sync() and sdk.current_rev == 2 and sdk._pending_settled.is_empty(), "valid retry did not publish delta")
	if sdk._outbound_queue.size() == 1:
		var payload: Dictionary = sdk._outbound_queue[0]["payload"]
		brief["state"][0] = "changed"
		target["label"] = "changed"
		_check(payload["state_brief"]["sample"]["state"] == ["original"]
			and payload["upserted_methods"][0]["targets"][0]["label"] == "queued target"
			and payload["settled_executions"][0]["execution_id"] == "retained", "queued delta aliases producer data")
	else:
		_check(false, "expected one validated delta")
	sdk.free()

func _test_voice_visual_cache() -> void:
	var shell := Shell.new()
	var fixture := Control.new()
	root.add_child(fixture)
	shell.voice_ctrl = MotVoiceCompanionController.new()
	shell.add_child(shell.voice_ctrl)
	shell._ptt_btn = Button.new()
	shell._vad_btn = Button.new()
	shell._tts_btn = Button.new()
	shell._endpoint_btn = Button.new()
	shell._voice_level_label = Label.new()
	shell._voice_status_label = Label.new()
	shell._feedback_label = Label.new()
	shell._feedback_panel = PanelContainer.new()
	for item in [shell._ptt_btn, shell._vad_btn, shell._tts_btn, shell._endpoint_btn,
		shell._voice_level_label, shell._voice_status_label, shell._feedback_label, shell._feedback_panel]:
		fixture.add_child(item)
	shell._refresh_voice_ui()
	shell._set_feedback("ready", false)
	shell._update_endpoint_pill("online", true)
	var normal := shell._ptt_btn.get_theme_stylebox(&"normal")
	var card := shell._feedback_panel.get_theme_stylebox(&"panel")
	var endpoint := shell._endpoint_btn.get_theme_stylebox(&"normal")
	shell._refresh_voice_ui()
	shell._set_feedback("ready", false)
	shell._update_endpoint_pill("new label", true)
	_check(shell._ptt_btn.get_theme_stylebox(&"normal") == normal
		and shell._feedback_panel.get_theme_stylebox(&"panel") == card
		and shell._endpoint_btn.get_theme_stylebox(&"normal") == endpoint
		and shell._endpoint_btn.text == "new label", "idle refresh replaced cached styleboxes")
	shell.voice_ctrl.ptt_held = true
	shell.voice_ctrl.mic_rms = 0.1
	shell._refresh_voice_ui()
	shell._set_feedback("blocked", true)
	shell._update_endpoint_pill("offline", false)
	_check(shell._ptt_btn.get_theme_stylebox(&"normal") != normal and shell._ptt_btn.text == "🔴 松开发送...", "held PTT visual did not update")
	_check(shell._voice_level_label.text == "▮▮▮▮▮▮▮▮", "meter visual did not update: " + shell._voice_level_label.text)
	_check(shell._feedback_panel.get_theme_stylebox(&"panel") != card, "blocked feedback card did not update")
	_check(shell._endpoint_btn.get_theme_stylebox(&"normal") != endpoint, "offline endpoint visual did not update")
	shell.voice_ctrl.ptt_held = false
	shell._refresh_voice_ui()
	shell._set_feedback("ready", false)
	_check(shell._ptt_btn.get_theme_stylebox(&"normal") == normal
		and shell._feedback_panel.get_theme_stylebox(&"panel") == card, "returning to idle did not reuse resources")
	shell.free()
	fixture.free()

func _test_sustained_step_sync_coalescing() -> void:
	var sdk := G2AOriginSDK.new()
	sdk.slot_id = "fixture"
	var snapshot := {"progress": 0}
	sdk.bind_state_module("sample", func(): return snapshot, func(): return [])
	sdk.bind_actor_subject("player", sdk)
	sdk.register_capability({"method_id": "test.sustained", "permitted_actors": ["player"], "params_schema": {}, "sustained": true},
		func(_actor, _subject, _args, _execution_id):
			snapshot["progress"] = 1
			sdk.notify_module_changed("sample", true)
			return G2AOriginSDK.started_executing())
	sdk.flush_full_sync()
	_check(sdk.current_rev == 1 and sdk._outbound_queue.size() == 1, "coalescing fixture did not queue its baseline")
	sdk._outbound_queue.clear()

	var reply := sdk.handle_origin_execute({
		"slot_id": "fixture", "epoch": 1, "kind": "invoke", "execution_id": "sustained",
		"actor": "player", "method_id": "test.sustained", "args": {},
	})
	_check(reply["state"] == "executing" and sdk.is_step_in_flight("sustained"), "sustained invocation did not start")
	_check(sdk._outbound_queue.is_empty() and sdk.current_rev == 1, "effect handler queued a pre-settlement sync")
	# A failed validation in between invocation and settlement must not drop significance.
	sdk.attach_extension_data("example", {"invalid": INF})
	_check(not sdk.flush_dirty_sync() and sdk._outbound_queue.is_empty(), "invalid intervening flush queued a sync")
	sdk.attach_extension_data("example", {"valid": true})
	sdk.complete_step("sustained", true, {"changed": true})
	_check(sdk._outbound_queue.size() == 1, "expected exactly one coalesced sync at settlement")
	if sdk._outbound_queue.size() == 1:
		var env: Dictionary = sdk._outbound_queue[0]
		var frame: Dictionary = env["payload"]
		var settled: Array = frame["settled_executions"]
		_check(env["operation"] == "origin.sync" and frame["mode"] == "delta"
			and frame["base_rev"] == 1 and frame["rev"] == 2 and frame["significant_event"]
			and frame["state_brief"]["sample"]["progress"] == 1
			and settled == [{"execution_id": "sustained", "state": "succeeded", "effect_summary": {"changed": true}}],
			"coalesced sync lost the state change, significance or settlement")
		sdk._outbound_queue.clear()
		snapshot["progress"] = 2
		sdk.notify_module_changed("sample")
		_check(sdk._outbound_queue.size() == 1 and not sdk._outbound_queue[0]["payload"]["significant_event"],
			"deferred significance leaked into the next sync")
	sdk.free()
