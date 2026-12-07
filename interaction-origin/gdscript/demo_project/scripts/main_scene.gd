extends Control
## Production demo: paired Hub registration, real game commands, and bounded offline ACK.

signal delivery_ready
signal shutdown_completed(acknowledged: bool)

const DemoLifecycle = preload("demo_lifecycle.gd")

var origin_sdk := G2AOriginSDK.new()
var loopback_srv := G2ALoopbackServer.new()
var _lifecycle := DemoLifecycle.new()

var at_chest: bool = false
var chest_opened: bool = false
var gold: int = 500
var timber: int = 0
var bench_running: bool = true
var is_delivery_ready := false
var startup_error := ""

var _status_label: Label
var _connection_label: Label
var _log_box: RichTextLabel
var _action_buttons: Array[Button] = []
var _emergency_button: Button
var _capabilities_accepted := false
var _baseline_accepted := false
var _online_presence_sent := false
var _online_presence_accepted := false
var _published := false
var _closing := false
var _offline_acknowledged := false
var _last_world_json := ""

func _ready() -> void:
	get_tree().auto_accept_quit = false
	_build_ui()
	_refresh_status()
	add_child(origin_sdk)
	loopback_srv.origin_sdk = origin_sdk
	add_child(loopback_srv)

	origin_sdk.slot_id = "slot-godot-demo"
	origin_sdk.ai_chat_delivered.connect(_on_ai_chat)
	origin_sdk.outbound_accepted.connect(_on_outbound_accepted)
	origin_sdk.outbound_failed.connect(_on_outbound_failed)
	if not origin_sdk.auto_discover_local_hub(true):
		_fail_startup("配对失败：" + origin_sdk.hub_discovery_error + "。请先启动桌面 Hub，再重新打开示例。")
		return
	var lifecycle := _lifecycle.acquire(origin_sdk.LocalPairing.runtime_path(), origin_sdk.slot_id)
	if not lifecycle["ok"]:
		_fail_startup(lifecycle["error"])
		return
	origin_sdk.current_epoch = lifecycle["epoch"]
	loopback_srv.shared_token = origin_sdk.origin_token

	origin_sdk.bind_actor_subject("companion", self)
	origin_sdk.bind_actor_subject("player", self)
	origin_sdk.bind_state_module("godot_world", _snapshot_world, _active_methods)

	origin_sdk.register_capability({
		"method_id": "#01",
		"name": "move_to",
		"description": "Walk companion to target",
		"permitted_actors": ["companion"],
		"params_schema": G2AOriginSDK.schema_builder().string_enum("target_id", ["chest_R"]).build(),
		"sustained": true,
		"risk_flags": [],
		"default_policy": "allow",
	}, _effect_move_to)

	origin_sdk.register_capability({
		"method_id": "#02",
		"name": "interact",
		"description": "Open chest directly without hotkey lock",
		"permitted_actors": ["companion"],
		"params_schema": G2AOriginSDK.schema_builder().string_enum("target_id", ["chest_R"]).build(),
		"sustained": false,
		"risk_flags": [],
		"default_policy": "allow",
	}, _effect_interact)

	origin_sdk.register_capability({
		"method_id": "#05",
		"name": "trade_resource",
		"description": "Buy timber for workshop",
		"permitted_actors": ["player"],
		"params_schema": G2AOriginSDK.schema_builder().string_enum("item", ["timber"]).integer_field("qty", true, true, 1, 10000).build(),
		"sustained": false,
		"risk_flags": ["economy_spend"],
		"default_policy": "confirm",
	}, _effect_trade)

	origin_sdk.register_capability({
		"method_id": "#06",
		"name": "resume_line",
		"description": "Resume halted carpentry bench",
		"permitted_actors": ["player"],
		"params_schema": G2AOriginSDK.schema_builder().string_enum("line_id", ["Bench_1"]).build(),
		"sustained": false,
		"risk_flags": [],
		"default_policy": "allow",
	}, _effect_resume_line)

	var exec_url := loopback_srv.start_listener()
	if exec_url.is_empty():
		_fail_startup("执行端口监听失败，未向 Hub 发布。请关闭占用端口的程序后重试。")
		return
	_published = true
	_set_actions_enabled(false)
	_connection_label.text = "已安全配对，正在等待 Hub 确认能力表与初始世界状态……"
	origin_sdk.publish_capabilities_and_baseline(exec_url)
	_append_log("[Origin] 已发布，等待 ACK。Hub=%s | Execute=%s" % [origin_sdk.hub_origin_url, exec_url])

func _fail_startup(message: String) -> void:
	_lifecycle.release()
	startup_error = message
	origin_sdk.sync_enabled = false
	_connection_label.text = message
	_append_log("[Origin] " + message)

func _on_outbound_accepted(operation: String, _request_id: String, payload: Dictionary) -> void:
	if operation == "origin.player_event" and payload.get("kind") == "presence_changed" and payload.get("online") == false:
		_offline_acknowledged = true
	if _closing:
		return
	if operation == "origin.capabilities":
		_capabilities_accepted = true
	if operation == "origin.sync" and payload.get("mode") == "full":
		_baseline_accepted = true
	if operation == "origin.player_event" and payload.get("kind") == "presence_changed" and payload.get("online") == true:
		_online_presence_accepted = true
	if operation == "origin.player_event" and payload.get("kind") == "emergency_stop":
		_append_log("[Player] Hub 已确认紧急停止。")
	if _capabilities_accepted and _baseline_accepted and not _online_presence_sent:
		_online_presence_sent = true
		_connection_label.text = "初始状态已确认，正在等待 Hub 确认玩家上线……"
		origin_sdk.report_player_presence(true, 1)
	if _capabilities_accepted and _baseline_accepted and _online_presence_accepted and not is_delivery_ready:
		is_delivery_ready = true
		_connection_label.text = "已就绪：Hub 已确认能力表、初始状态和玩家上线。工坊采购需要在 Hub 面板批准。"
		_set_actions_enabled(true)
		_append_log("[Origin] Ready：capabilities、full sync 与 presence online 已获 accepted。")
		delivery_ready.emit()

func _on_outbound_failed(operation: String, _request_id: String, _payload: Dictionary, http_status: int, transport_result: int) -> void:
	is_delivery_ready = false
	_set_actions_enabled(false)
	if _closing:
		return
	_connection_label.text = "Hub 通信未确认（%s，HTTP %d，transport %d）。请检查 Hub；不要重复提交不确定命令。" % [operation, http_status, transport_result]
	_append_log("[Origin] 发送未确认：%s HTTP=%d transport=%d" % [operation, http_status, transport_result])

func _notification(what: int) -> void:
	if what == NOTIFICATION_WM_CLOSE_REQUEST:
		request_shutdown()

func _exit_tree() -> void:
	_lifecycle.release()

func request_shutdown(exit_code: int = 0) -> void:
	if _closing:
		return
	_closing = true
	is_delivery_ready = false
	_set_actions_enabled(false)
	_connection_label.text = "正在通知 Hub 玩家离线，最多等待 3.5 秒……"
	if _published:
		origin_sdk.report_player_presence(false, 0)
		var deadline := Time.get_ticks_msec() + 3500
		while not _offline_acknowledged and Time.get_ticks_msec() < deadline:
			await get_tree().process_frame
	else:
		origin_sdk.sync_enabled = false
	loopback_srv.stop_listener()
	_lifecycle.release()
	_append_log("[Origin] 离线 ACK=%s；执行监听已关闭。" % str(_offline_acknowledged))
	shutdown_completed.emit(_offline_acknowledged)
	get_tree().quit(exit_code if _offline_acknowledged or not _published else 1)

func _snapshot_world() -> Dictionary:
	return {
		"at_chest": at_chest,
		"chest_opened": chest_opened,
		"gold": gold,
		"timber": timber,
		"bench_running": bench_running,
	}

func _active_methods() -> Array:
	var grants: Array = []
	if not chest_opened:
		grants.append({
			"method_id": "#01",
			"actor": "companion",
			"readiness": "ready",
			"targets": [{"target_id": "chest_R", "label": "Right Wooden Chest", "readiness": "ready", "player_anchor": "right 4.0m"}],
		})
		grants.append({
			"method_id": "#02",
			"actor": "companion",
			"readiness": "ready" if at_chest else "staged",
			"targets": [{
				"target_id": "chest_R",
				"label": "Right Wooden Chest",
				"readiness": "ready" if at_chest else "staged",
				"player_anchor": "right 4.0m",
				"prerequisite_hint": "" if at_chest else "requires_proximity",
			}],
		})
	grants.append({"method_id": "#05", "actor": "player", "readiness": "ready" if gold >= 40 else "staged", "targets": []})
	if not bench_running:
		grants.append({
			"method_id": "#06",
			"actor": "player",
			"readiness": "ready" if timber >= 20 else "staged",
			"targets": [{
				"target_id": "Bench_1",
				"label": "Carpentry Bench 1",
				"readiness": "ready" if timber >= 20 else "staged",
				"alert_tag": "halted_no_material" if timber < 20 else "",
			}],
		})
	return grants

func _effect_move_to(_actor: String, _subj: Variant, _args: Dictionary, exec_id: String) -> Dictionary:
	_append_log("[Origin] #01 move_to executing (0.4s simulated pathfinding)...")
	var timer := get_tree().create_timer(0.4)
	var token := origin_sdk.create_step_token(exec_id)
	timer.timeout.connect(func():
		if not token.is_in_flight():
			return
		at_chest = true
		token.complete_succeeded({"arrived": "chest_R"})
		_append_log("[Origin] #01 已到达右侧宝箱，已同步动作结算。")
		_refresh_status()
	)
	return {"state": "executing", "cancel_fn": func(): _append_log("[Origin] #01 move_to cancelled!")}

func _effect_interact(_actor: String, _subj: Variant, _args: Dictionary, _exec_id: String) -> Dictionary:
	if not at_chest or chest_opened:
		return {"state": "failed", "failure_reason": "chest_not_ready"}
	chest_opened = true
	_append_log("[Origin] #02 interact succeeded -> Right Chest opened (gold +50)!")
	gold += 50
	_refresh_status()
	return {"state": "succeeded", "effect_summary": {"loot": ["gold_50"]}}

func _effect_trade(_actor: String, _subj: Variant, args: Dictionary, _exec_id: String) -> Dictionary:
	var qty := int(args.get("qty", 20))
	if qty < 1 or qty > 10000 or gold < qty * 2:
		return {"state": "failed", "failure_reason": "invalid_quantity_or_insufficient_gold"}
	gold -= qty * 2
	timber += qty
	_append_log("[Origin] #05 trade_resource bought %d timber!" % qty)
	_refresh_status()
	return {"state": "succeeded", "effect_summary": {"timber": timber, "gold": gold}}

func _effect_resume_line(_actor: String, _subj: Variant, _args: Dictionary, _exec_id: String) -> Dictionary:
	if bench_running or timber < 20:
		return {"state": "failed", "failure_reason": "bench_not_ready"}
	timber -= 20
	bench_running = true
	_append_log("[Origin] #06 resume_line -> Bench_1 resumed production!")
	_refresh_status()
	return {"state": "succeeded", "effect_summary": {"bench_running": true}}

func _on_ai_chat(audience: String, text: String) -> void:
	_append_log("[AI Companion -> %s] %s" % [audience, text])

func _build_ui() -> void:
	var vbox := VBoxContainer.new()
	vbox.name = "Layout"
	vbox.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT, Control.PRESET_MODE_MINSIZE, 20)
	vbox.add_theme_constant_override("separation", 12)
	add_child(vbox)

	var title := Label.new()
	title.text = "G2A 游戏伙伴示例 · 右侧宝箱与木工工坊"
	vbox.add_child(title)

	_connection_label = Label.new()
	_connection_label.text = "正在读取本机 Hub 配对信息……"
	_connection_label.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	vbox.add_child(_connection_label)

	_status_label = Label.new()
	vbox.add_child(_status_label)

	var hbox := HBoxContainer.new()
	hbox.name = "Actions"
	hbox.add_theme_constant_override("separation", 10)
	vbox.add_child(hbox)

	var btn_chest := Button.new()
	btn_chest.name = "ChestCommand"
	btn_chest.text = "1. 让伙伴打开右侧宝箱"
	btn_chest.pressed.connect(_on_chest_pressed)
	hbox.add_child(btn_chest)

	var btn_alert := Button.new()
	btn_alert.name = "WorkshopAlert"
	btn_alert.text = "2. 工坊缺料（需批准采购）"
	btn_alert.pressed.connect(_on_workshop_pressed)
	hbox.add_child(btn_alert)

	_emergency_button = Button.new()
	_emergency_button.name = "EmergencyStop"
	_emergency_button.text = "紧急停止"
	_emergency_button.pressed.connect(_on_emergency_stop_pressed)
	hbox.add_child(_emergency_button)
	_action_buttons.assign([btn_chest, btn_alert])
	_set_actions_enabled(false)

	var btn_exit := Button.new()
	btn_exit.text = "退出示例"
	btn_exit.pressed.connect(request_shutdown)
	hbox.add_child(btn_exit)

	_log_box = RichTextLabel.new()
	_log_box.size_flags_vertical = Control.SIZE_EXPAND_FILL
	vbox.add_child(_log_box)

func _on_chest_pressed() -> void:
	if not is_delivery_ready or _closing:
		return
	_append_log("[Player] Command -> 打开右侧的宝箱")
	origin_sdk.report_player_command("打开右侧的宝箱")

func _on_emergency_stop_pressed() -> void:
	if not _published or _closing:
		return
	origin_sdk.report_emergency_stop()
	_append_log("[Player] 本地动作已停止；Hub 停止通知尚未确认。不确定请求需人工对账，不会自动重放。")

func _on_workshop_pressed() -> void:
	if not is_delivery_ready or _closing:
		return
	var already_halted := not bench_running and timber == 0
	bench_running = false
	timber = 0
	_refresh_status()
	_append_log("[Game Signal] Bench_1 halted_no_material -> notify_module_changed(true)")
	origin_sdk.notify_module_changed("godot_world", true)
	if already_halted:
		_append_log("[Player] 请求重新处理工坊缺料；若刚拒绝过采购，请等待约 60 秒再手动重试。新命令仍须在 Hub 面板批准，不会自动重试。")
		origin_sdk.report_player_command("采购20份木材并恢复工坊生产")

func _set_actions_enabled(enabled: bool) -> void:
	for button in _action_buttons:
		button.disabled = not enabled
	if _emergency_button != null:
		_emergency_button.disabled = not _published or _closing

func _refresh_status() -> void:
	if _status_label != null:
		_status_label.text = "金币：%d | 木材：%d | 工坊：%s | 已到宝箱旁：%s | 宝箱：%s" % [
			gold, timber, "生产中" if bench_running else "缺料停工", "是" if at_chest else "否", "已打开" if chest_opened else "未打开"
		]
	var world_json := JSON.stringify(_snapshot_world())
	if world_json != _last_world_json:
		_last_world_json = world_json
		print("G2A_DEMO_WORLD: " + world_json)

func _append_log(line: String) -> void:
	print(line)
	if _log_box != null:
		_log_box.append_text(line + "\n")
