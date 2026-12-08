extends Control
## Standalone Sokoban Game integrated with official G2AOriginSDK plugin & Local Game Summary Terminal.

const BoardCanvas = preload("res://board_canvas.gd")

const LEVELS := [
	{
		"title": "第 1 关 · 四向自由推箱工坊",
		"rows": [
			"#########",
			"#   .   #",
			"# .   . #",
			"#  $ $  #",
			"#   @   #",
			"#   $   #",
			"#       #",
			"#########",
		]
	},
	{
		"title": "第 2 关 · 双箱对位庭院",
		"rows": [
			"########",
			"#  . . #",
			"#  $ $ #",
			"#      #",
			"#  @   #",
			"########",
		]
	},
	{
		"title": "第 3 关 · 回旋走廊解谜",
		"rows": [
			"#########",
			"# .   . #",
			"#  $ $  #",
			"#  # #  #",
			"#   @   #",
			"#       #",
			"#########",
		]
	}
]

const DIRS := {
	"up": Vector2i(0, -1),
	"down": Vector2i(0, 1),
	"left": Vector2i(-1, 0),
	"right": Vector2i(1, 0),
}

const DIR_ZH := {
	"up": "上",
	"down": "下",
	"left": "左",
	"right": "右",
}

var origin_url: String = "http://127.0.0.1:19211"
var slot_id: String = "slot-sokoban"

var sdk: G2AOriginSDK
var listener: G2ALoopbackServer
var execute_url: String = ""
var hub_connected: bool = false

var current_level_idx: int = 0
var grid_w: int = 0
var grid_h: int = 0
var walls: Dictionary = {}
var goals: Dictionary = {}
var boxes: Dictionary = {}
var player_pos: Vector2i = Vector2i.ZERO
var moves: int = 0
var pushes: int = 0
var won: bool = false
var last_feedback: String = "准备就绪：等待你的推箱指令"
var step_busy: bool = false

# UI nodes
var _canvas: Control
var _conn_label: Label
var _stats_label: Label
var _feedback_panel: PanelContainer
var _feedback_label: Label
var _cmd_input: LineEdit
var _log_box: RichTextLabel
var _switch_ep_btn: Button

func _ready() -> void:
	var win := get_window()
	if win != null:
		win.visible = true
		win.mode = Window.MODE_WINDOWED
		DisplayServer.window_set_mode(DisplayServer.WINDOW_MODE_WINDOWED)
		DisplayServer.window_set_flag(DisplayServer.WINDOW_FLAG_ALWAYS_ON_TOP, true)
		DisplayServer.window_move_to_foreground()
		win.grab_focus()
		get_tree().create_timer(0.8).timeout.connect(func():
			DisplayServer.window_set_flag(DisplayServer.WINDOW_FLAG_ALWAYS_ON_TOP, false)
		)
	var env_url := OS.get_environment("MOT_ORIGIN_URL").strip_edges()
	if env_url != "":
		origin_url = env_url
	var env_slot := OS.get_environment("MOT_SLOT_ID").strip_edges()
	if env_slot != "":
		slot_id = env_slot

	_build_ui()
	_load_level(0, false)
	_init_g2a_plugin()

func _build_ui() -> void:
	var bg := ColorRect.new()
	bg.color = Color("#EBF1F8")
	bg.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	add_child(bg)

	var root_margin := MarginContainer.new()
	root_margin.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	for side in ["margin_left", "margin_right", "margin_top", "margin_bottom"]:
		root_margin.add_theme_constant_override(side, 16)
	add_child(root_margin)

	var main_vbox := VBoxContainer.new()
	main_vbox.add_theme_constant_override("separation", 12)
	root_margin.add_child(main_vbox)

	# Top Header Bar
	var top_bar := HBoxContainer.new()
	top_bar.add_theme_constant_override("separation", 10)
	main_vbox.add_child(top_bar)

	var title_lbl := Label.new()
	title_lbl.text = "📦 Mot 推箱子 · G2A 引擎插件实机联调"
	title_lbl.add_theme_font_size_override("font_size", 20)
	title_lbl.add_theme_color_override("font_color", Color("#0F172A"))
	top_bar.add_child(title_lbl)

	var spacer := Control.new()
	spacer.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	top_bar.add_child(spacer)

	_conn_label = Label.new()
	_conn_label.add_theme_font_size_override("font_size", 13)
	_conn_label.add_theme_color_override("font_color", Color("#15803D"))
	top_bar.add_child(_conn_label)

	_switch_ep_btn = Button.new()
	_switch_ep_btn.text = "切换端点 (19211⇄19210)"
	_switch_ep_btn.pressed.connect(_on_toggle_endpoint)
	top_bar.add_child(_switch_ep_btn)

	# Content Split: Left Board Canvas + Right Companion Console
	var content_hbox := HBoxContainer.new()
	content_hbox.size_flags_vertical = Control.SIZE_EXPAND_FILL
	content_hbox.add_theme_constant_override("separation", 16)
	main_vbox.add_child(content_hbox)

	var board_card := PanelContainer.new()
	board_card.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	board_card.size_flags_vertical = Control.SIZE_EXPAND_FILL
	board_card.size_flags_stretch_ratio = 1.35
	var board_style := StyleBoxFlat.new()
	board_style.bg_color = Color("#FFFFFF")
	board_style.border_color = Color("#CBD5E1")
	board_style.set_border_width_all(1)
	board_style.set_corner_radius_all(12)
	board_card.add_theme_stylebox_override("panel", board_style)
	content_hbox.add_child(board_card)

	_canvas = BoardCanvas.new()
	_canvas.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_canvas.size_flags_vertical = Control.SIZE_EXPAND_FILL
	board_card.add_child(_canvas)

	# Right HUD & Command Console
	var side_card := PanelContainer.new()
	side_card.custom_minimum_size = Vector2(380, 0)
	side_card.size_flags_vertical = Control.SIZE_EXPAND_FILL
	var side_style := board_style.duplicate()
	side_style.set_content_margin_all(16)
	side_card.add_theme_stylebox_override("panel", side_style)
	content_hbox.add_child(side_card)

	var side_vbox := VBoxContainer.new()
	side_vbox.add_theme_constant_override("separation", 10)
	side_card.add_child(side_vbox)

	# Level Switcher Row
	var lvl_row := HBoxContainer.new()
	lvl_row.add_theme_constant_override("separation", 6)
	side_vbox.add_child(lvl_row)
	for i in range(LEVELS.size()):
		var b := Button.new()
		b.text = "第 %d 关" % (i + 1)
		b.pressed.connect(func(): _load_level(i, true))
		lvl_row.add_child(b)
	var reset_btn := Button.new()
	reset_btn.text = "重置本关"
	reset_btn.pressed.connect(func(): _load_level(current_level_idx, true))
	lvl_row.add_child(reset_btn)

	_stats_label = Label.new()
	_stats_label.add_theme_font_size_override("font_size", 14)
	_stats_label.add_theme_color_override("font_color", Color("#1E293B"))
	side_vbox.add_child(_stats_label)

	# Physical Feedback Banner
	_feedback_panel = PanelContainer.new()
	var fb_style := StyleBoxFlat.new()
	fb_style.bg_color = Color("#E0F2FE")
	fb_style.border_color = Color("#7DD3FC")
	fb_style.set_border_width_all(1)
	fb_style.set_corner_radius_all(8)
	fb_style.set_content_margin_all(10)
	_feedback_panel.add_theme_stylebox_override("panel", fb_style)
	side_vbox.add_child(_feedback_panel)

	_feedback_label = Label.new()
	_feedback_label.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	_feedback_label.add_theme_font_size_override("font_size", 13)
	_feedback_label.add_theme_color_override("font_color", Color("#0369A1"))
	_feedback_panel.add_child(_feedback_label)

	# Quick Push Instruction Buttons
	var quick_title := Label.new()
	quick_title.text = "快捷语音/文字指令测试（也可键盘 WASD 手动推）："
	quick_title.add_theme_font_size_override("font_size", 12)
	quick_title.add_theme_color_override("font_color", Color("#475569"))
	side_vbox.add_child(quick_title)

	var quick_grid := GridContainer.new()
	quick_grid.columns = 2
	quick_grid.add_theme_constant_override("h_separation", 8)
	quick_grid.add_theme_constant_override("v_separation", 6)
	side_vbox.add_child(quick_grid)

	for cmd_text in ["往上推箱子", "往左推箱子", "往右推箱子", "往下推箱子"]:
		var qb := Button.new()
		qb.text = "🗣️ " + cmd_text
		qb.size_flags_horizontal = Control.SIZE_EXPAND_FILL
		qb.pressed.connect(func(): _send_player_command(cmd_text))
		quick_grid.add_child(qb)

	# Free-text Command Input
	var input_row := HBoxContainer.new()
	input_row.add_theme_constant_override("separation", 6)
	side_vbox.add_child(input_row)

	_cmd_input = LineEdit.new()
	_cmd_input.placeholder_text = "输入任意指令，如：往上推箱子 / 往左推两格"
	_cmd_input.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_cmd_input.text_submitted.connect(func(txt): _send_player_command(txt))
	input_row.add_child(_cmd_input)

	var send_btn := Button.new()
	send_btn.text = "发送"
	send_btn.pressed.connect(func(): _send_player_command(_cmd_input.text))
	input_row.add_child(send_btn)

	# Live Bidirectional Log
	var log_title := Label.new()
	log_title.text = "双向通信与伴玩实时反馈日志："
	log_title.add_theme_font_size_override("font_size", 12)
	log_title.add_theme_color_override("font_color", Color("#475569"))
	side_vbox.add_child(log_title)

	_log_box = RichTextLabel.new()
	_log_box.size_flags_vertical = Control.SIZE_EXPAND_FILL
	_log_box.scroll_following = true
	_log_box.bbcode_enabled = false
	_log_box.add_theme_color_override("default_color", Color("#1E293B"))
	_log_box.add_theme_font_size_override("normal_font_size", 12)
	var log_style := StyleBoxFlat.new()
	log_style.bg_color = Color("#F8FAFC")
	log_style.border_color = Color("#E2E8F0")
	log_style.set_border_width_all(1)
	log_style.set_corner_radius_all(8)
	log_style.set_content_margin_all(8)
	_log_box.add_theme_stylebox_override("normal", log_style)
	side_vbox.add_child(_log_box)

func _init_g2a_plugin() -> void:
	sdk = G2AOriginSDK.new()
	sdk.slot_id = slot_id
	sdk.hub_origin_url = origin_url
	add_child(sdk)

	listener = G2ALoopbackServer.new()
	listener.origin_sdk = sdk
	add_child(listener)

	sdk.outbound_accepted.connect(_on_sdk_accepted)
	sdk.outbound_failed.connect(_on_sdk_failed)
	sdk.ai_chat_delivered.connect(_on_companion_chat)

	sdk.bind_actor_subject("player", self)
	sdk.bind_state_module("sokoban", Callable(self, "snapshot_world"), Callable(self, "active_methods"))
	sdk.register_capability({
		"method_id": "#20",
		"name": "sokoban_move",
		"description": "Move player one grid cell (up, down, left, right). Pushing an adjacent crate moves the crate one cell forward if the cell beyond is free.",
		"permitted_actors": ["player"],
		"params_schema": G2AOriginSDK.schema_builder().string_enum("direction", ["up", "down", "left", "right"]).build(),
		"sustained": true,
		"risk_flags": [],
		"default_policy": "allow",
	}, Callable(self, "effect_move"))

	execute_url = listener.start_listener()
	_update_conn_badge("正在连接 " + origin_url + " ...", false)
	_append_log("[插件] G2AOriginSDK 已启动本地回调监听: " + execute_url)
	sdk.publish_capabilities_and_baseline(execute_url)
	sdk.report_player_presence(true, 1)

func _on_toggle_endpoint() -> void:
	if origin_url.ends_with(":19211"):
		origin_url = "http://127.0.0.1:19210"
	else:
		origin_url = "http://127.0.0.1:19211"
	sdk.hub_origin_url = origin_url
	hub_connected = false
	_update_conn_badge("正在切换至 " + origin_url + " ...", false)
	_append_log("[插件] 切换上报终端至: " + origin_url)
	sdk.publish_capabilities_and_baseline(execute_url)
	sdk.report_player_presence(true, 1)

func _on_sdk_accepted(operation: String, _req_id: String, _payload: Dictionary) -> void:
	if not hub_connected:
		hub_connected = true
		var target_name := "本地游戏信息汇总终端 (19211)" if origin_url.ends_with(":19211") else "本地商业化聚合平台 (19210)"
		_update_conn_badge("🟢 已对接：" + target_name + " · 槽位 " + slot_id, true)
		_append_log("[连接成功] 已向 " + target_name + " 完成能力表与棋盘同步 (" + operation + ")")

func _on_sdk_failed(operation: String, _req_id: String, _payload: Dictionary, status: int, transport: int) -> void:
	hub_connected = false
	_update_conn_badge("🔴 终端未响应 (" + origin_url + ")", false)
	_append_log("[连接异常] %s HTTP=%d transport=%d" % [operation, status, transport])

func _on_companion_chat(_audience: String, text: String) -> void:
	_append_log("🤖 [伴玩] " + text)

func _send_player_command(raw_text: String) -> void:
	var cleaned := raw_text.strip_edges()
	if cleaned == "":
		return
	_cmd_input.text = ""
	_cmd_input.release_focus()
	_append_log("🧑 [你] " + cleaned)
	_set_feedback("⏳ 已发送指令「" + cleaned + "」至汇总终端，等待伴玩执行…", false)
	sdk.report_player_command(cleaned)

func _load_level(idx: int, bump_epoch: bool) -> void:
	current_level_idx = clampi(idx, 0, LEVELS.size() - 1)
	var rows: Array = LEVELS[current_level_idx]["rows"]
	walls.clear()
	goals.clear()
	boxes.clear()
	grid_h = rows.size()
	grid_w = (rows[0] as String).length()
	for y in range(grid_h):
		var r: String = rows[y]
		for x in range(grid_w):
			var ch := r.substr(x, 1)
			var p := Vector2i(x, y)
			if ch == "#":
				walls[p] = true
			if ch in [".", "+", "*"]:
				goals[p] = true
			if ch in ["$", "*"]:
				boxes[p] = true
			if ch in ["@", "+"]:
				player_pos = p
	moves = 0
	pushes = 0
	won = _check_won()
	step_busy = false
	_set_feedback("已加载 " + LEVELS[current_level_idx]["title"] + "。试试说「往上推箱子」或「往左推箱子」！", false)
	_sync_visuals()
	if bump_epoch and sdk != null:
		sdk.advance_epoch()
		_append_log("🔄 [关卡重置] 已加载 " + LEVELS[current_level_idx]["title"] + " 并同步新 Epoch=" + str(sdk.current_epoch))

func snapshot_world() -> Dictionary:
	var board: Array[String] = []
	for y in range(grid_h):
		var line := ""
		for x in range(grid_w):
			var p := Vector2i(x, y)
			var ch := "." if goals.has(p) else " "
			if walls.has(p):
				ch = "#"
			elif boxes.has(p):
				ch = "*" if goals.has(p) else "$"
			elif player_pos == p:
				ch = "+" if goals.has(p) else "@"
			line += ch
		board.append(line)
	return {
		"format": "sokoban/ascii-v1",
		"level": current_level_idx + 1,
		"board": board,
		"moves": moves,
		"pushes": pushes,
		"won": won,
		"last_feedback": last_feedback,
	}

func active_methods() -> Array:
	return [{
		"method_id": "#20",
		"actor": "player",
		"readiness": "ready" if not won else "staged",
		"targets": [],
	}]

func effect_move(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if step_busy:
		return G2AOriginSDK.immediate_failed("movement_in_progress")
	var direction: String = str(args.get("direction", ""))
	if not DIRS.has(direction):
		return G2AOriginSDK.immediate_failed("invalid_direction")
	if won:
		return G2AOriginSDK.immediate_failed("level_already_completed")

	var delta: Vector2i = DIRS[direction]
	var dz: String = DIR_ZH[direction]
	var next_pos := player_pos + delta

	# Case 1: Player hits a wall directly — play physical bump recoil!
	if _is_wall(next_pos):
		step_busy = true
		var tok_wall := sdk.create_step_token(execution_id)
		var msg_wall := "💥 受阻反馈：往【%s】撞上了墙壁，无法通行！" % dz
		_set_feedback(msg_wall, true)
		_append_log(msg_wall)
		_canvas.play_bump_anim(player_pos, delta, false, Vector2i.ZERO, next_pos, func():
			step_busy = false
			if tok_wall.is_in_flight():
				tok_wall.complete_succeeded({"direction": direction, "moved": false, "pushed": false, "bumped": true, "reason": "wall_collision"})
		)
		return G2AOriginSDK.started_executing(func(): step_busy = false)

	# Case 2: Next cell has a crate! Check cell beyond crate.
	if boxes.has(next_pos):
		var beyond := next_pos + delta
		if _is_wall(beyond) or boxes.has(beyond):
			step_busy = true
			var tok_blk := sdk.create_step_token(execution_id)
			var obs := "墙壁" if _is_wall(beyond) else "另一个箱子"
			var msg_blk := "💥 受阻反馈：箱子【%s】方紧贴%s，顶住推不动！" % [dz, obs]
			_set_feedback(msg_blk, true)
			_append_log(msg_blk)
			_canvas.play_bump_anim(player_pos, delta, true, next_pos, beyond, func():
				step_busy = false
				if tok_blk.is_in_flight():
					tok_blk.complete_succeeded({"direction": direction, "moved": false, "pushed": false, "bumped": true, "reason": "box_blocked"})
			)
			return G2AOriginSDK.started_executing(func(): step_busy = false)

		# Valid crate push! Update logical board & play smooth crate push animation
		step_busy = true
		var prev_player := player_pos
		var box_from := next_pos
		var box_to := beyond
		boxes.erase(box_from)
		boxes[box_to] = true
		player_pos = next_pos
		moves += 1
		pushes += 1
		won = _check_won()
		var on_goal := goals.has(box_to)
		var goal_tag := "（🎯 已推入目标点！）" if on_goal else ""
		var msg_push := "📦 真实推箱反馈：箱子已向【%s】推动 1 格！(%d,%d → %d,%d)%s" % [dz, box_from.x, box_from.y, box_to.x, box_to.y, goal_tag]
		_set_feedback(msg_push, false)
		_append_log(msg_push)
		_sync_visuals()

		var tok_push := sdk.create_step_token(execution_id)
		_canvas.play_move_anim(prev_player, player_pos, delta, true, box_from, box_to, func():
			step_busy = false
			if tok_push.is_in_flight():
				tok_push.complete_succeeded({
					"direction": direction,
					"moved": true,
					"pushed": true,
					"box_to": [box_to.x, box_to.y],
					"on_goal": on_goal,
					"won": won,
				})
		)
		return G2AOriginSDK.started_executing(func(): step_busy = false)

	# Case 3: Normal player step (walking into position)
	step_busy = true
	var prev_p := player_pos
	player_pos = next_pos
	moves += 1
	_set_feedback("🚶 角色走位：向【%s】移动 1 步 → (%d,%d)" % [dz, player_pos.x, player_pos.y], false)
	_sync_visuals()
	var tok_walk := sdk.create_step_token(execution_id)
	_canvas.play_move_anim(prev_p, player_pos, delta, false, Vector2i.ZERO, Vector2i.ZERO, func():
		step_busy = false
		if tok_walk.is_in_flight():
			tok_walk.complete_succeeded({
				"direction": direction,
				"moved": true,
				"pushed": false,
				"player": [player_pos.x, player_pos.y],
				"won": won,
			})
	)
	return G2AOriginSDK.started_executing(func(): step_busy = false)

func _unhandled_key_input(event: InputEvent) -> void:
	if not event is InputEventKey or not event.pressed or event.echo:
		return
	if _cmd_input != null and _cmd_input.has_focus():
		return
	if step_busy or won:
		return
	var key_map := {
		KEY_UP: "up", KEY_W: "up",
		KEY_DOWN: "down", KEY_S: "down",
		KEY_LEFT: "left", KEY_A: "left",
		KEY_RIGHT: "right", KEY_D: "right",
	}
	var dir: String = key_map.get(event.physical_keycode, key_map.get(event.keycode, ""))
	if dir != "":
		_manual_step(dir)
		get_viewport().set_input_as_handled()

func _manual_step(direction: String) -> void:
	var delta: Vector2i = DIRS[direction]
	var dz: String = DIR_ZH[direction]
	var nxt := player_pos + delta
	if _is_wall(nxt):
		step_busy = true
		_set_feedback("💥 手动移动受阻：【%s】方是墙壁" % dz, true)
		_canvas.play_bump_anim(player_pos, delta, false, Vector2i.ZERO, nxt, func(): step_busy = false)
		return
	if boxes.has(nxt):
		var beyond := nxt + delta
		if _is_wall(beyond) or boxes.has(beyond):
			step_busy = true
			_set_feedback("💥 手动推箱受阻：箱子【%s】方被挡住" % dz, true)
			_canvas.play_bump_anim(player_pos, delta, true, nxt, beyond, func(): step_busy = false)
			return
		step_busy = true
		var prev_p := player_pos
		boxes.erase(nxt)
		boxes[beyond] = true
		player_pos = nxt
		moves += 1
		pushes += 1
		won = _check_won()
		_set_feedback("📦 手动推箱：向【%s】推动箱子 → (%d,%d)" % [dz, beyond.x, beyond.y], false)
		_sync_visuals()
		_canvas.play_move_anim(prev_p, player_pos, delta, true, nxt, beyond, func():
			step_busy = false
			sdk.notify_module_changed("sokoban", true)
		)
		return
	step_busy = true
	var prev := player_pos
	player_pos = nxt
	moves += 1
	_sync_visuals()
	_canvas.play_move_anim(prev, player_pos, delta, false, Vector2i.ZERO, Vector2i.ZERO, func():
		step_busy = false
		sdk.notify_module_changed("sokoban", true)
	)

func _is_wall(p: Vector2i) -> bool:
	return p.x < 0 or p.y < 0 or p.x >= grid_w or p.y >= grid_h or walls.has(p)

func _check_won() -> bool:
	if boxes.is_empty():
		return false
	for b in boxes.keys():
		if not goals.has(b):
			return false
	return true

func _count_on_goal() -> int:
	var c := 0
	for b in boxes.keys():
		if goals.has(b):
			c += 1
	return c

func _sync_visuals() -> void:
	if _canvas != null:
		_canvas.sync_board(grid_w, grid_h, walls, goals, boxes, player_pos, won)
	if _stats_label != null:
		_stats_label.text = "%s\n步数: %d  ｜  推箱: %d 次  ｜  已就位: %d / %d" % [
			LEVELS[current_level_idx]["title"],
			moves,
			pushes,
			_count_on_goal(),
			boxes.size()
		]

func _set_feedback(msg: String, is_blocked: bool) -> void:
	last_feedback = msg
	if _feedback_label != null:
		_feedback_label.text = msg
		_feedback_label.add_theme_color_override("font_color", Color("#991B1B") if is_blocked else Color("#0369A1"))
	if _feedback_panel != null:
		var st := _feedback_panel.get_theme_stylebox("panel") as StyleBoxFlat
		if st != null:
			st.bg_color = Color("#FEE2E2") if is_blocked else Color("#E0F2FE")
			st.border_color = Color("#FCA5A5") if is_blocked else Color("#7DD3FC")

func _update_conn_badge(txt: String, ok: bool) -> void:
	if _conn_label != null:
		_conn_label.text = txt
		_conn_label.add_theme_color_override("font_color", Color("#15803D") if ok else Color("#B45309"))

func _append_log(line: String) -> void:
	print(line)
	if _log_box != null:
		_log_box.append_text(line + "\n")

func _notification(what: int) -> void:
	if what == NOTIFICATION_WM_CLOSE_REQUEST:
		if sdk != null:
			sdk.report_player_presence(false, 0)
		if listener != null:
			listener.stop_listener()
		get_tree().quit(0)
