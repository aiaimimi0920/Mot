extends SceneTree
## Focused local boundary tests; the existing engine_regressions checks remain intact.

const Pairing = preload("res://addons/g2a_origin/g2a_local_pairing.gd")
const Lifecycle = preload("res://scripts/demo_lifecycle.gd")

class QuietDemo extends "res://scripts/main_scene.gd":
	func _ready() -> void:
		pass

var _checks := 0
var _failed := false

func _initialize() -> void:
	call_deferred("_run")

func _check(condition: bool, message: String) -> void:
	_checks += 1
	if not condition:
		_failed = true
		printerr("FAIL: " + message)

func _run() -> void:
	var manifest := {"g2a_version": "0.0.1", "pid": 123, "origin_url": "http://127.0.0.1:19210"}
	var pair := manifest.duplicate(true)
	pair["origin_token"] = "origin-secret"
	pair["core_token"] = "core-secret"
	var result := Pairing.validate_pair(manifest, pair)
	_check(result["ok"] and result["origin_token"] == "origin-secret", "Valid pair rejected")
	_check(not result.has("core_token"), "Core credential escaped Origin pairing")
	for url in ["https://127.0.0.1:19210", "http://localhost:19210", "http://127.0.0.1:0", "http://127.0.0.1:65536", "http://example.com:19210", "http://127.0.0.1:19210/path", "http://user@127.0.0.1:19210", "http://127.0.0.1:19210?x=1"]:
		_check(not Pairing.is_loopback_origin(url), "Nonliteral loopback origin accepted: " + url)
	_check(Pairing.is_loopback_origin("http://[::1]:19210"), "IPv6 literal loopback rejected")
	for field in ["pid", "origin_url", "g2a_version", "origin_token"]:
		var damaged := pair.duplicate(true)
		damaged[field] = 124 if field == "pid" else "bad"
		if field == "origin_token":
			damaged[field] = "bad\r\nInjected: yes"
		_check(not Pairing.validate_pair(manifest, damaged)["ok"], "Damaged pairing accepted: " + field)
	_check(not Pairing.validate_pair(manifest, {})["ok"], "Empty sidecar accepted")
	_check(Pairing.discover(false, "res://tests/fixtures/legacy.runtime.json")["ok"], "Legacy manifest compatibility lost")
	_check(not Pairing.discover(true, "res://tests/fixtures/legacy.runtime.json")["ok"], "Required pairing accepted a legacy manifest")
	_check(Pairing.discover(true, "res://tests/fixtures/paired.runtime.json")["ok"], "Paired discovery failed")
	_check(not Pairing.discover(false, "res://tests/fixtures/damaged.runtime.json")["ok"], "Damaged sidecar fell back to legacy discovery")

	var sdk := G2AOriginSDK.new()
	var accepted: Array = []
	var failed: Array = []
	sdk.outbound_accepted.connect(func(operation, request_id, payload):
		accepted.append([operation, request_id, payload])
	)
	sdk.outbound_failed.connect(func(operation, request_id, payload, status, transport):
		failed.append([operation, request_id, payload, status, transport])
	)
	var frame := {"operation": "origin.sync", "request_id": "ack-1", "payload": {"mode": "full"}}
	sdk._inflight_env = frame
	var reply := {"g2a_version": "0.0.1", "request_id": "ack-1", "acceptance": "accepted", "error": null}
	sdk._on_worker_completed(HTTPRequest.RESULT_SUCCESS, 200, PackedStringArray(), JSON.stringify(reply).to_utf8_buffer())
	_check(accepted.size() == 1 and accepted[0][2]["mode"] == "full", "Exact full ACK was not exposed")
	sdk._inflight_env = frame
	reply["request_id"] = "wrong-request"
	sdk._on_worker_completed(HTTPRequest.RESULT_SUCCESS, 200, PackedStringArray(), JSON.stringify(reply).to_utf8_buffer())
	_check(accepted.size() == 1 and failed.size() == 1, "Mismatched ACK was accepted")
	sdk._outbound_queue.clear()
	sdk._discovery_blocked = true
	sdk._post_to_hub("origin.capabilities", {})
	_check(sdk._outbound_queue.is_empty() and failed.size() == 2, "Invalid discovery fell back to unauthenticated delivery")
	sdk._discovery_blocked = false
	sdk.report_player_presence(false, 0)
	var queued_before := sdk._outbound_queue.size()
	sdk._exit_tree()
	_check(sdk._offline_reported and sdk._outbound_queue.size() == queued_before, "Exit repeated offline presence")
	sdk.free()
	_test_pairing_downgrade()
	_test_epoch_and_instance()
	await _test_demo_failure_stop()
	print("GODOT_PAIRING_REGRESSIONS: ", _checks, " checks; ", "FAIL" if _failed else "PASS")
	quit(1 if _failed else 0)

func _test_pairing_downgrade() -> void:
	var had_override := OS.has_environment("G2A_HUB_RUNTIME_FILE")
	var old_override := OS.get_environment("G2A_HUB_RUNTIME_FILE")
	OS.set_environment("G2A_HUB_RUNTIME_FILE", ProjectSettings.globalize_path("res://tests/fixtures/paired.runtime.json"))
	var sdk := G2AOriginSDK.new()
	_check(sdk.auto_discover_local_hub(), "Initial trusted pairing failed")
	sdk._post_to_hub("origin.sync", {"mode": "full"})
	var pending := sdk._outbound_queue.duplicate(true)
	OS.set_environment("G2A_HUB_RUNTIME_FILE", ProjectSettings.globalize_path("res://tests/fixtures/legacy.runtime.json"))
	_check(not sdk.auto_discover_local_hub(), "Trusted SDK downgraded to legacy anonymous discovery")
	_check(sdk._discovery_blocked and sdk.origin_token.is_empty(), "Pairing downgrade did not fail closed")
	sdk._pump_outbound_queue()
	_check(sdk._outbound_queue == pending, "Pairing downgrade dispatched or lost old FIFO")
	_check(not sdk.auto_discover_local_hub() and sdk._discovery_blocked, "Repeated discovery cleared required-pairing latch")
	if had_override:
		OS.set_environment("G2A_HUB_RUNTIME_FILE", old_override)
	else:
		OS.unset_environment("G2A_HUB_RUNTIME_FILE")
	sdk.free()

func _test_epoch_and_instance() -> void:
	_check(Lifecycle.next_epoch(10, 100) == 100, "Epoch did not advance to current time")
	_check(Lifecycle.next_epoch(100, 50) == 101, "Clock rollback reused an epoch")
	_check(Lifecycle.next_epoch(1.5, 100) == 0 and Lifecycle.next_epoch(9007199254740991, 100) == 0, "Invalid epoch was accepted")
	var first := Lifecycle.new()
	var second := Lifecycle.new()
	var runtime := ProjectSettings.globalize_path("res://tests/fixtures/paired.runtime.json")
	_check(first.acquire_instance(runtime, "regression-single-instance"), "First demo could not acquire instance guard")
	_check(not second.acquire_instance(runtime, "regression-single-instance"), "Second same-slot demo acquired instance guard")
	first.release()
	_check(second.acquire_instance(runtime, "regression-single-instance"), "Released instance guard remained locked")
	second.release()

func _test_demo_failure_stop() -> void:
	var demo := QuietDemo.new()
	root.add_child(demo)
	demo._build_ui()
	demo._published = true
	demo._on_outbound_accepted("origin.capabilities", "caps", {})
	demo._on_outbound_accepted("origin.sync", "full", {"mode": "full"})
	_check(not demo.is_delivery_ready and demo._online_presence_sent, "Demo became Ready before online presence ACK")
	demo._on_outbound_accepted("origin.player_event", "online", {"kind": "presence_changed", "online": true})
	_check(demo.is_delivery_ready, "Online presence ACK did not enable Ready")
	demo.origin_sdk._outbound_queue.clear()
	demo.origin_sdk.bind_actor_subject("companion", demo)
	demo.origin_sdk.register_capability({
		"method_id": "#01", "permitted_actors": ["companion"],
		"params_schema": G2AOriginSDK.schema_builder().string_enum("target_id", ["chest_R"]).build()
	}, demo._effect_move_to)
	demo.origin_sdk.handle_origin_execute({
		"slot_id": "slot-companion", "epoch": 1, "kind": "invoke", "execution_id": "stop-moving",
		"method_id": "#01", "actor": "companion", "args": {"target_id": "chest_R"},
	})
	var uncertain := {"operation": "origin.player_event", "request_id": "unknown-command", "payload": {"kind": "player_command"}}
	demo.origin_sdk._inflight_env = uncertain
	demo.origin_sdk._on_worker_completed(HTTPRequest.RESULT_CANT_CONNECT, 0, PackedStringArray(), PackedByteArray())
	demo._on_outbound_failed("origin.player_event", "unknown-command", {}, 0, HTTPRequest.RESULT_CANT_CONNECT)
	var stop_button: Button = demo.get_node("Layout/Actions/EmergencyStop")
	_check(not demo.is_delivery_ready and not stop_button.disabled, "Transport failure disabled local emergency stop")
	stop_button.pressed.emit()
	_check(not demo.origin_sdk.is_step_in_flight("stop-moving"), "Emergency button did not cancel local sustained action")
	_check(demo.origin_sdk._delivery_needs_reconciliation and demo.origin_sdk._outbound_queue[0] == uncertain, "Emergency stop replayed uncertain player event")
	_check(demo.origin_sdk._outbound_queue.back()["payload"]["kind"] == "emergency_stop", "Emergency stop did not retain Hub notification")
	await create_timer(0.5).timeout
	_check(not demo.at_chest, "Cancelled delayed movement still changed the world")
	demo._closing = true
	demo._set_actions_enabled(false)
	_check(stop_button.disabled, "Closing demo kept emergency controls enabled")
	demo.origin_sdk.free()
	demo.loopback_srv.free()
	demo.free()
