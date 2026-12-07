extends Node
## Shared demo transport: private pairing, three ACK startup, and bounded offline ACK.

signal state_changed
signal message(text: String)
signal stop_acknowledged
signal shutdown_completed(acknowledged: bool)

const Lifecycle = preload("demo_lifecycle.gd")

var sdk := G2AOriginSDK.new()
var listener := G2ALoopbackServer.new()
var is_ready := false
var startup_error := ""
var published := false
var closing := false
var _lifecycle := Lifecycle.new()
var _capabilities_ack := false
var _full_ack := false
var _online_sent := false
var _online_ack := false
var _offline_ack := false

func start_game(host: Node, slot_id: String, module_name: String, capability: Dictionary, effect_method: String) -> void:
	add_child(sdk)
	listener.origin_sdk = sdk
	add_child(listener)
	sdk.slot_id = slot_id
	sdk.outbound_accepted.connect(_accepted)
	sdk.outbound_failed.connect(_failed)
	sdk.ai_chat_delivered.connect(func(_audience, text): message.emit("[Agent] " + text))
	if not sdk.auto_discover_local_hub(true):
		_startup_failed("配对失败：" + sdk.hub_discovery_error + "。请先启动桌面 Hub。")
		return
	var lease := _lifecycle.acquire(sdk.LocalPairing.runtime_path(), sdk.slot_id)
	if not lease["ok"]:
		_startup_failed(lease["error"])
		return
	sdk.current_epoch = lease["epoch"]
	listener.shared_token = sdk.origin_token
	sdk.bind_actor_subject("player", host)
	sdk.bind_state_module(module_name, Callable(host, "snapshot_world"), Callable(host, "active_methods"))
	sdk.register_capability(capability, Callable(host, effect_method))
	var execute_url := listener.start_listener()
	if execute_url.is_empty():
		_startup_failed("执行监听失败，未发布游戏能力。")
		return
	published = true
	state_changed.emit()
	message.emit("已配对，等待 Hub 确认能力、初始状态和玩家上线。")
	sdk.publish_capabilities_and_baseline(execute_url)

func _startup_failed(reason: String) -> void:
	startup_error = reason
	sdk.sync_enabled = false
	_lifecycle.release()
	message.emit(reason)
	state_changed.emit()

func _accepted(operation: String, _request_id: String, payload: Dictionary) -> void:
	if operation == "origin.player_event" and payload.get("kind") == "presence_changed":
		if payload.get("online") == false:
			_offline_ack = true
		elif payload.get("online") == true:
			_online_ack = true
	if closing:
		return
	if operation == "origin.capabilities":
		_capabilities_ack = true
	if operation == "origin.sync" and payload.get("mode") == "full":
		_full_ack = true
	if operation == "origin.player_event" and payload.get("kind") == "emergency_stop":
		stop_acknowledged.emit()
	if _capabilities_ack and _full_ack and not _online_sent:
		_online_sent = true
		sdk.report_player_presence(true, 1)
	if _capabilities_ack and _full_ack and _online_ack and not is_ready:
		is_ready = true
		message.emit("已就绪：Hub 已确认游戏状态与在线状态。请在 Hub 面板授权独立 Agent。")
		state_changed.emit()

func _failed(operation: String, _request_id: String, _payload: Dictionary, status: int, transport: int) -> void:
	is_ready = false
	if not closing:
		message.emit("Hub 通信未确认：%s HTTP=%d transport=%d；不要重复提交不确定命令，可紧急停止本地动作。" % [operation, status, transport])
	state_changed.emit()

func shutdown(exit_code: int = 0) -> void:
	if closing:
		return
	closing = true
	is_ready = false
	state_changed.emit()
	if published:
		sdk.report_player_presence(false, 0)
		var deadline := Time.get_ticks_msec() + 3500
		while not _offline_ack and Time.get_ticks_msec() < deadline:
			await get_tree().process_frame
	else:
		sdk.sync_enabled = false
	listener.stop_listener()
	_lifecycle.release()
	shutdown_completed.emit(_offline_ack)
	get_tree().quit(exit_code if _offline_ack or not published else 1)

func _exit_tree() -> void:
	_lifecycle.release()
