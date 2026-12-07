extends "demo_game_connection.gd"
## Only for the explicitly configured, ephemeral non-desktop Hub fixture.
## Keep the packaged ACK lifecycle, Godot state projection and real effect handler.
func start_game(host: Node, slot_id: String, module_name: String, capability: Dictionary, effect_method: String) -> void:
	var port := OS.get_environment("MOT_TEST_ORIGIN_PORT").to_int()
	var token := OS.get_environment("MOT_TEST_ORIGIN_TOKEN")
	if port < 1 or port > 65535 or token.length() != 32:
		print("TRIAL_START_FAILURE invalid_endpoint")
		_startup_failed("Invalid explicit test Origin endpoint")
		return
	sdk.hub_origin_url = "http://127.0.0.1:%d" % port
	sdk.origin_token = token
	add_child(sdk)
	listener.origin_sdk = sdk
	listener.shared_token = token
	add_child(listener)
	sdk.slot_id = slot_id
	sdk.outbound_accepted.connect(_accepted)
	sdk.outbound_failed.connect(_failed)
	sdk.ai_chat_delivered.connect(func(_audience, text): message.emit("[Agent] " + text))
	var runtime := sdk.LocalPairing.runtime_path()
	print("TRIAL_START lease port=", _lifecycle.instance_lock_port(runtime, slot_id))
	var lease := _lifecycle.acquire(runtime, slot_id)
	if not lease["ok"]:
		print("TRIAL_START_FAILURE lease")
		_startup_failed(lease["error"])
		return
	sdk.current_epoch = lease["epoch"]
	sdk.bind_actor_subject("player", host)
	sdk.bind_state_module(module_name, Callable(host, "snapshot_world"), Callable(host, "active_methods"))
	# The fixture game explicitly requires a Hub player prompt even for low-risk moves.
	var gated := capability.duplicate(true)
	gated["default_policy"] = "confirm"
	sdk.register_capability(gated, Callable(host, effect_method))
	var execute_url := listener.start_listener()
	if execute_url.is_empty():
		print("TRIAL_START_FAILURE origin_listener")
		_startup_failed("No loopback Origin listener")
		return
	published = true
	state_changed.emit()
	sdk.publish_capabilities_and_baseline(execute_url)
