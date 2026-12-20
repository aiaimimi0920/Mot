extends Control
## Streamlined Pixel-Arcade Host Shell (`res://main.tscn`) for Mot G2A Testbed.
## Includes minimal single-row two-level navigation (`Game` -> `Scene`), spacious pixel-art game stage,
## and a clean 2-tab right sidebar (`伴玩` | `用例 (10)`) for 1-click visual & daily regression testing.

const PixelSkin = MotTestbedTheme.PixelSkin
const VoiceStatus = preload("res://core/voice_status.gd")
const _VOICE_METER := [
	"▯▯▯▯▯▯▯▯", "▮▯▯▯▯▯▯▯", "▮▮▯▯▯▯▯▯", "▮▮▮▯▯▯▯▯", "▮▮▮▮▯▯▯▯",
	"▮▮▮▮▮▯▯▯", "▮▮▮▮▮▮▯▯", "▮▮▮▮▮▮▮▯", "▮▮▮▮▮▮▮▮",
]

var origin_url: String = "http://127.0.0.1:19210"
var _origin_token := OS.get_environment("MOT_SESSION_ORIGIN_TOKEN")
var slot_override: String = ""

var sdk: G2AOriginSDK = null
var listener: G2ALoopbackServer = null
var execute_url: String = ""
var hub_connected: bool = false

var current_game_idx: int = 0
var current_scene_idx: int = 0
var active_scene: MotTestSceneBase = null
var active_slot_id: String = ""
var _retired_slot_epochs: Dictionary = {}

var test_runner: MotSokobanNLTestRunner = null
var memory_test_runner: MotMemoryNLTestRunner = null
var chest_test_runner: MotChestNLTestRunner = null
var minesweeper_test_runner: MotMinesweeperNLTestRunner = null
var cipher_test_runner: MotCipherNLTestRunner = null
var gomoku_test_runner: MotGomokuNLTestRunner = null
var blackjack_test_runner: MotBlackjackNLTestRunner = null
var extraction_test_runner: MotExtractionNLTestRunner = null
var merchant_test_runner: MotMerchantNLTestRunner = null
var lights_out_test_runner: MotLightsOutNLTestRunner = null
var hanoi_test_runner: MotHanoiNLTestRunner = null
var card_24_test_runner: MotCard24NLTestRunner = null
var nim_test_runner: MotNimNLTestRunner = null
var water_jugs_test_runner: MotWaterJugsNLTestRunner = null
var connect_four_test_runner: MotConnectFourNLTestRunner = null
var expedition_test_runner: MotExpeditionNLTestRunner = null

var voice_ctrl: MotVoiceCompanionController = null
var voice_tts_in_automated_tests: bool = false
var _key_v_ptt_active: bool = false
var _ptt_stop_sent: bool = false
var _voice_card: PanelContainer
var _ptt_btn: Button
var _vad_btn: Button
var _tts_btn: Button
var _voice_level_label: Label
var _voice_status_label: Label

# UI controls
var _game_selector: OptionButton
var _subscene_selector: OptionButton
var _prev_scene_btn: Button
var _next_scene_btn: Button
var _endpoint_btn: Button
var _scene_mount: MarginContainer
var _status_bar_label: Label
var _hint_bar_label: Label
var _feedback_panel: PanelContainer
var _feedback_label: Label
var _voice_stop_feedback := ""
var _live_feedback_mode := ""

# Right sidebar mode switcher (`伴玩` vs `用例`)
var _mode_bar: HBoxContainer
var _tab_play_btn: Button
var _tab_test_btn: Button
var _play_controls_box: VBoxContainer
var _test_controls_box: VBoxContainer
var _test_summary_label: Label
var _run_all_tests_btn: Button
var _case_list_vbox: VBoxContainer
var _case_row_labels: Array[Label] = []
var _case_run_btns: Array[Button] = []

var _primary_quick_box: VBoxContainer
var _secondary_quick_grid: GridContainer
var _cmd_input: LineEdit
var _pending_text_request_id := ""
var _pending_text_feedback := ""
var _log_box: RichTextLabel

func _ready() -> void:
	theme = MotTestbedTheme.build_dark_theme()
	_configure_window()

	var env_url := OS.get_environment("MOT_ORIGIN_URL").strip_edges()
	if OS.has_environment("MOT_SESSION_ORIGIN_TOKEN"):
		OS.unset_environment("MOT_SESSION_ORIGIN_TOKEN")
		var port := env_url.trim_prefix("http://127.0.0.1:")
		if not MotVoiceCompanionController.valid_token(_origin_token) or not env_url.begins_with("http://127.0.0.1:") \
				or port != str(port.to_int()) or port.to_int() < 1 or port.to_int() > 65535:
			push_error("Invalid private Origin session")
			get_tree().quit(1)
			return
	if env_url != "":
		origin_url = env_url
	slot_override = OS.get_environment("MOT_SLOT_ID").strip_edges()

	_build_shell_ui()
	_init_loopback_listener()
	_init_voice_companion()
	if not _origin_token.is_empty():
		OS.unset_environment("MOT_VOICE_TOKEN")
	_init_automated_test_runner()

	var initial_pair := _resolve_initial_selection()
	_select_and_mount(initial_pair.x, initial_pair.y, true)

func _configure_window() -> void:
	if DisplayServer.get_name() == "headless":
		return
	var win := get_window()
	if win == null:
		return
	win.visible = true
	win.mode = Window.MODE_WINDOWED
	DisplayServer.window_set_mode(DisplayServer.WINDOW_MODE_WINDOWED)
	if OS.get_environment("MOT_SKIP_AUTOSIZE") == "1":
		return
	var screen_idx := DisplayServer.window_get_current_screen()
	var usable := DisplayServer.screen_get_usable_rect(screen_idx)
	if usable.size.x >= 1200 and usable.size.y >= 720:
		var target_w := maxi(int(float(usable.size.x) * 0.88), mini(1560, usable.size.x - 40))
		var target_h := maxi(int(float(usable.size.y) * 0.88), mini(960, usable.size.y - 40))
		var target_size := Vector2i(mini(target_w, usable.size.x), mini(target_h, usable.size.y))
		win.size = target_size
		win.position = usable.position + (usable.size - target_size) / 2

func _resolve_initial_selection() -> Vector2i:
	if MotTestSceneBase.f6_pending_scene_path != "":
		var f6_path := MotTestSceneBase.f6_pending_scene_path
		MotTestSceneBase.f6_pending_scene_path = ""
		var found_f6 := MotSceneRegistry.find_by_scene_path(f6_path)
		if found_f6.x >= 0:
			return found_f6

	for arg in OS.get_cmdline_user_args():
		if arg.begins_with("--scene="):
			var q := arg.substr("--scene=".length()).strip_edges()
			var found_cli := MotSceneRegistry.find_by_query(q)
			if found_cli.x >= 0:
				return found_cli
		elif arg.begins_with("--game="):
			var gq := arg.substr("--game=".length()).strip_edges()
			var found_game := MotSceneRegistry.find_by_query(gq)
			if found_game.x >= 0:
				return found_game

	var env_scene := OS.get_environment("MOT_SCENE_ID").strip_edges()
	if env_scene != "":
		var found_env := MotSceneRegistry.find_by_query(env_scene)
		if found_env.x >= 0:
			return found_env

	return Vector2i(0, 0)

func _build_shell_ui() -> void:
	var bg := ColorRect.new()
	bg.color = MotTestbedTheme.BG_APP
	bg.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	add_child(bg)

	var root_margin := MarginContainer.new()
	root_margin.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	for side in ["margin_left", "margin_right", "margin_top", "margin_bottom"]:
		root_margin.add_theme_constant_override(side, 16)
	add_child(root_margin)

	var root_vbox := VBoxContainer.new()
	root_vbox.add_theme_constant_override("separation", 14)
	root_margin.add_child(root_vbox)

	# Single-Row Minimal Pixel Header Bar
	var header_card := PanelContainer.new()
	header_card.add_theme_stylebox_override(
		"panel",
		MotTestbedTheme.make_pixel_card_box(MotTestbedTheme.BG_CARD, MotTestbedTheme.BORDER_CARD, 16, 10)
	)
	root_vbox.add_child(header_card)

	var nav_row := HBoxContainer.new()
	nav_row.add_theme_constant_override("separation", 10)
	header_card.add_child(nav_row)

	var brand_lbl := Label.new()
	brand_lbl.text = "◆ MOT"
	brand_lbl.add_theme_font_override("font", MotTestbedTheme.semibold_font())
	brand_lbl.add_theme_font_size_override("font_size", 22)
	brand_lbl.add_theme_color_override("font_color", MotTestbedTheme.TEXT_ACCENT)
	nav_row.add_child(brand_lbl)

	# Level 1: Game Dropdown
	_game_selector = OptionButton.new()
	_game_selector.custom_minimum_size = Vector2(165, 42)
	for gi in range(MotSceneRegistry.game_count()):
		var g := MotSceneRegistry.get_game(gi)
		_game_selector.add_item(str(g.get("title", g.get("game_id", ""))), gi)
	MotTestbedTheme.style_option_button(_game_selector)
	_game_selector.item_selected.connect(_on_game_selected)
	nav_row.add_child(_game_selector)

	# Level 2: Sub-Scene Dropdown + Prev / Next
	_prev_scene_btn = Button.new()
	_prev_scene_btn.text = "◀"
	_prev_scene_btn.custom_minimum_size = Vector2(42, 42)
	_prev_scene_btn.pressed.connect(func(): _step_subscene(-1))
	nav_row.add_child(_prev_scene_btn)

	_subscene_selector = OptionButton.new()
	_subscene_selector.custom_minimum_size = Vector2(215, 42)
	MotTestbedTheme.style_option_button(_subscene_selector)
	_subscene_selector.item_selected.connect(_on_subscene_selected)
	nav_row.add_child(_subscene_selector)

	_next_scene_btn = Button.new()
	_next_scene_btn.text = "▶"
	_next_scene_btn.custom_minimum_size = Vector2(42, 42)
	_next_scene_btn.pressed.connect(func(): _step_subscene(1))
	nav_row.add_child(_next_scene_btn)

	var reset_btn := Button.new()
	reset_btn.text = "重置"
	reset_btn.tooltip_text = "重开当前场景，清除本局进度"
	reset_btn.custom_minimum_size = Vector2(78, 42)
	reset_btn.pressed.connect(_on_reset_scene_pressed)
	nav_row.add_child(reset_btn)

	var stop_btn := Button.new()
	stop_btn.text = "停止"
	stop_btn.tooltip_text = "停止伴玩动作与语音（Ctrl+Shift+F12）"
	stop_btn.custom_minimum_size = Vector2(78, 42)
	MotTestbedTheme.style_pixel_button(
		stop_btn,
		Color("#5E1B26"),
		Color("#7A2230"),
		Color("#46131C"),
		Color("#E11D48"),
		Color("#FFE4E6")
	)
	stop_btn.pressed.connect(_on_emergency_stop_pressed)
	nav_row.add_child(stop_btn)

	var spacer := Control.new()
	spacer.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	nav_row.add_child(spacer)

	_endpoint_btn = Button.new()
	_endpoint_btn.text = "● 连接中..."
	_endpoint_btn.tooltip_text = "点击切换连接终端（聚合平台 19210 ⇄ 终端 CLI 19211）"
	_endpoint_btn.custom_minimum_size = Vector2(175, 42)
	_endpoint_btn.disabled = not _origin_token.is_empty()
	_endpoint_btn.pressed.connect(_on_toggle_endpoint)
	nav_row.add_child(_endpoint_btn)

	# Main Workspace Split
	var body_hbox := HBoxContainer.new()
	body_hbox.size_flags_vertical = Control.SIZE_EXPAND_FILL
	body_hbox.add_theme_constant_override("separation", 14)
	root_vbox.add_child(body_hbox)

	# Left Pixel Stage Card
	var left_card := PanelContainer.new()
	left_card.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	left_card.size_flags_vertical = Control.SIZE_EXPAND_FILL
	left_card.size_flags_stretch_ratio = 1.85
	left_card.add_theme_stylebox_override(
		"panel",
		MotTestbedTheme.make_pixel_card_box(MotTestbedTheme.BG_CARD, MotTestbedTheme.BORDER_CARD, 14, 14)
	)
	body_hbox.add_child(left_card)

	var left_vbox := VBoxContainer.new()
	left_vbox.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	left_vbox.size_flags_vertical = Control.SIZE_EXPAND_FILL
	left_vbox.add_theme_constant_override("separation", 10)
	left_card.add_child(left_vbox)

	_scene_mount = MarginContainer.new()
	_scene_mount.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_scene_mount.size_flags_vertical = Control.SIZE_EXPAND_FILL
	left_vbox.add_child(_scene_mount)

	var hud_bar := HBoxContainer.new()
	left_vbox.add_child(hud_bar)

	_status_bar_label = Label.new()
	_status_bar_label.text = "装载中..."
	_status_bar_label.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_status_bar_label.add_theme_font_override("font", MotTestbedTheme.semibold_font())
	_status_bar_label.add_theme_font_size_override("font_size", 18)
	_status_bar_label.add_theme_color_override("font_color", MotTestbedTheme.TEXT_PRIMARY)
	hud_bar.add_child(_status_bar_label)

	_hint_bar_label = Label.new()
	_hint_bar_label.text = "WASD / 方向键移动"
	_hint_bar_label.add_theme_font_size_override("font_size", 16)
	_hint_bar_label.add_theme_color_override("font_color", MotTestbedTheme.TEXT_MUTED)
	hud_bar.add_child(_hint_bar_label)

	# Right Minimal Companion & Automated Test Sidebar
	var right_card := PanelContainer.new()
	right_card.custom_minimum_size = Vector2(420, 0)
	right_card.size_flags_vertical = Control.SIZE_EXPAND_FILL
	right_card.add_theme_stylebox_override(
		"panel",
		MotTestbedTheme.make_pixel_card_box(MotTestbedTheme.BG_CARD, MotTestbedTheme.BORDER_CARD, 16, 16)
	)
	body_hbox.add_child(right_card)

	var right_vbox := VBoxContainer.new()
	right_vbox.add_theme_constant_override("separation", 10)
	right_card.add_child(right_vbox)

	# Clean 2-Tab Pixel Mode Switcher (`伴玩` | `自动测试 (10)`)
	_mode_bar = HBoxContainer.new()
	_mode_bar.add_theme_constant_override("separation", 8)
	right_vbox.add_child(_mode_bar)

	_tab_play_btn = Button.new()
	_tab_play_btn.text = "伴玩互动"
	_tab_play_btn.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_tab_play_btn.custom_minimum_size = Vector2(0, 38)
	_tab_play_btn.pressed.connect(func(): _switch_sidebar_tab(false))
	_mode_bar.add_child(_tab_play_btn)

	_tab_test_btn = Button.new()
	_tab_test_btn.text = "自动用例 (%d)" % MotSokobanNLTestSuite.count()
	_tab_test_btn.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_tab_test_btn.custom_minimum_size = Vector2(0, 38)
	_tab_test_btn.pressed.connect(func(): _switch_sidebar_tab(true))
	_mode_bar.add_child(_tab_test_btn)

	# Status Banner (shared across both tabs)
	_feedback_panel = PanelContainer.new()
	_feedback_panel.add_theme_stylebox_override(
		"panel",
		MotTestbedTheme.make_pixel_card_box(Color("#152338"), Color("#38BDF8"), 14, 10)
	)
	right_vbox.add_child(_feedback_panel)

	_feedback_label = Label.new()
	_feedback_label.text = "准备就绪"
	_feedback_label.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	_feedback_label.add_theme_font_size_override("font_size", 17)
	_feedback_label.add_theme_color_override("font_color", Color("#E0F2FE"))
	_feedback_panel.add_child(_feedback_label)

	# Tab A: Normal Play Controls
	_play_controls_box = VBoxContainer.new()
	_play_controls_box.add_theme_constant_override("separation", 10)
	right_vbox.add_child(_play_controls_box)

	var quick_heading := Label.new()
	quick_heading.text = "伴玩快捷指令 · 不直接操作牌桌或棋盘"
	quick_heading.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	_play_controls_box.add_child(quick_heading)

	_primary_quick_box = VBoxContainer.new()
	_primary_quick_box.add_theme_constant_override("separation", 8)
	_play_controls_box.add_child(_primary_quick_box)

	_secondary_quick_grid = GridContainer.new()
	_secondary_quick_grid.columns = 2
	_secondary_quick_grid.add_theme_constant_override("h_separation", 10)
	_secondary_quick_grid.add_theme_constant_override("v_separation", 8)
	_play_controls_box.add_child(_secondary_quick_grid)

	# Dual-Mode Real-Time Voice Companion Control Card (`按住说话 (V)` + `自由麦 VAD + 开口随时打断`)
	_voice_card = PanelContainer.new()
	_voice_card.add_theme_stylebox_override(
		"panel",
		MotTestbedTheme.make_pixel_card_box(Color("#131D30"), Color("#33415E"), 12, 8)
	)
	_play_controls_box.add_child(_voice_card)

	var voice_vbox := VBoxContainer.new()
	voice_vbox.add_theme_constant_override("separation", 6)
	_voice_card.add_child(voice_vbox)

	var voice_btn_row := HBoxContainer.new()
	voice_btn_row.add_theme_constant_override("separation", 6)
	voice_vbox.add_child(voice_btn_row)

	_ptt_btn = Button.new()
	_ptt_btn.text = "🎙 按住说话 (V)"
	_ptt_btn.tooltip_text = "按住此按钮或 V 键说话。松开后结束录音，有识别结果才会尝试发送给伴玩。"
	_ptt_btn.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_ptt_btn.custom_minimum_size = Vector2(0, 40)
	_ptt_btn.add_theme_font_size_override("font_size", 16)
	MotTestbedTheme.apply_pixel_skin(_ptt_btn, PixelSkin.PTT_IDLE)
	_ptt_btn.button_down.connect(_begin_ptt_interaction)
	_ptt_btn.button_up.connect(_end_ptt_interaction)
	voice_btn_row.add_child(_ptt_btn)

	var mic_menu := MenuButton.new()
	_vad_btn = mic_menu
	_vad_btn.text = "麦克风关"
	_vad_btn.tooltip_text = "选择本次收音模式。仅按 V 也会打开麦克风保留短暂预录；选择关闭可停止采集。"
	_vad_btn.custom_minimum_size = Vector2(104, 40)
	_vad_btn.add_theme_font_size_override("font_size", 15)
	var menu := mic_menu.get_popup()
	menu.add_item("关闭麦克风", 0)
	menu.add_item("开启麦克风，仅按住 V 发送", 1)
	menu.add_item("开启自由麦，自动识别并发送", 2)
	menu.id_pressed.connect(func(id: int):
		if voice_ctrl != null and id >= 0 and id <= 2:
			voice_ctrl.set_interaction_mode(["off", "push_to_talk_only", "dual_active"][id])
	)
	voice_btn_row.add_child(_vad_btn)

	_tts_btn = Button.new()
	_tts_btn.text = "🔊 语音"
	_tts_btn.tooltip_text = "切换伴玩口语语音播报 (TTS)"
	_tts_btn.custom_minimum_size = Vector2(82, 40)
	_tts_btn.add_theme_font_size_override("font_size", 15)
	_tts_btn.pressed.connect(func():
		if voice_ctrl != null:
			voice_ctrl.toggle_tts()
			_refresh_voice_ui()
	)
	voice_btn_row.add_child(_tts_btn)

	var voice_meta_row := HBoxContainer.new()
	voice_meta_row.add_theme_constant_override("separation", 8)
	voice_vbox.add_child(voice_meta_row)

	_voice_level_label = Label.new()
	_voice_level_label.text = "▯▯▯▯▯▯▯▯"
	_voice_level_label.add_theme_font_size_override("font_size", 13)
	_voice_level_label.add_theme_color_override("font_color", Color("#38BDF8"))
	voice_meta_row.add_child(_voice_level_label)

	_voice_status_label = Label.new()
	_voice_status_label.text = "语音引擎连接中..."
	_voice_status_label.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_voice_status_label.clip_text = true
	_voice_status_label.add_theme_font_size_override("font_size", 13)
	_voice_status_label.add_theme_color_override("font_color", MotTestbedTheme.TEXT_MUTED)
	voice_meta_row.add_child(_voice_status_label)

	var input_row := HBoxContainer.new()
	input_row.add_theme_constant_override("separation", 8)
	_play_controls_box.add_child(input_row)

	_cmd_input = LineEdit.new()
	_cmd_input.keep_editing_on_text_submit = true
	_cmd_input.placeholder_text = "输入伴玩指令..."
	_cmd_input.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_cmd_input.custom_minimum_size = Vector2(0, 44)
	_cmd_input.text_submitted.connect(func(txt: String): _send_player_command(txt, true))
	input_row.add_child(_cmd_input)

	var send_btn := Button.new()
	send_btn.text = "发送"
	send_btn.custom_minimum_size = Vector2(82, 44)
	MotTestbedTheme.style_pixel_button(
		send_btn,
		Color("#1D4ED8"),
		Color("#2563EB"),
		Color("#1E3A8A"),
		Color("#60A5FA")
	)
	send_btn.pressed.connect(func(): _send_player_command(_cmd_input.text, true))
	input_row.add_child(send_btn)

	# Tab B: Automated 10-Case Test Suite Drawer (hidden by default to keep main UI minimal!)
	_test_controls_box = VBoxContainer.new()
	_test_controls_box.visible = false
	_test_controls_box.add_theme_constant_override("separation", 8)
	right_vbox.add_child(_test_controls_box)

	var test_top_row := HBoxContainer.new()
	test_top_row.add_theme_constant_override("separation", 8)
	_test_controls_box.add_child(test_top_row)

	_run_all_tests_btn = Button.new()
	_run_all_tests_btn.text = "▶ 全部运行 (10)"
	_run_all_tests_btn.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_run_all_tests_btn.custom_minimum_size = Vector2(0, 42)
	MotTestbedTheme.style_pixel_button(
		_run_all_tests_btn,
		Color("#15803D"),
		Color("#16A34A"),
		Color("#14532D"),
		Color("#4ADE80")
	)
	_run_all_tests_btn.pressed.connect(func():
		var r := _active_test_runner()
		if r != null:
			_reset_case_row_badges()
			r.run_all()
	)
	test_top_row.add_child(_run_all_tests_btn)

	var stop_test_btn := Button.new()
	stop_test_btn.text = "■ 中止"
	stop_test_btn.custom_minimum_size = Vector2(82, 42)
	stop_test_btn.pressed.connect(func():
		_stop_any_running_tests(true)
		_set_feedback("已中止自动测试", true)
		_append_log("■ 已中止自动测试队列")
	)
	test_top_row.add_child(stop_test_btn)

	_test_summary_label = Label.new()
	_test_summary_label.text = "点击 ▶ 运行全部 10 个自然语言用例，或单测任意一项"
	_test_summary_label.add_theme_font_size_override("font_size", 15)
	_test_summary_label.add_theme_color_override("font_color", MotTestbedTheme.TEXT_MUTED)
	_test_controls_box.add_child(_test_summary_label)

	var scroll := ScrollContainer.new()
	scroll.custom_minimum_size = Vector2(0, 265)
	scroll.horizontal_scroll_mode = ScrollContainer.SCROLL_MODE_DISABLED
	_test_controls_box.add_child(scroll)

	_case_list_vbox = VBoxContainer.new()
	_case_list_vbox.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_case_list_vbox.add_theme_constant_override("separation", 5)
	scroll.add_child(_case_list_vbox)
	_rebuild_case_list_for_game("sokoban")

	# Shared Companion Feed
	var log_header := HBoxContainer.new()
	right_vbox.add_child(log_header)

	var log_lbl := Label.new()
	log_lbl.text = "伴玩动态"
	log_lbl.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	log_lbl.add_theme_font_size_override("font_size", 16)
	log_lbl.add_theme_color_override("font_color", MotTestbedTheme.TEXT_MUTED)
	log_header.add_child(log_lbl)

	var clear_log_btn := Button.new()
	clear_log_btn.text = "清空"
	clear_log_btn.custom_minimum_size = Vector2(68, 32)
	clear_log_btn.pressed.connect(func():
		if _log_box != null:
			_log_box.clear()
	)
	log_header.add_child(clear_log_btn)

	_log_box = RichTextLabel.new()
	_log_box.size_flags_vertical = Control.SIZE_EXPAND_FILL
	_log_box.scroll_following = true
	_log_box.bbcode_enabled = false
	_log_box.selection_enabled = true
	right_vbox.add_child(_log_box)

	_switch_sidebar_tab(false)

func _init_loopback_listener() -> void:
	listener = G2ALoopbackServer.new()
	listener.shared_token = _origin_token
	add_child(listener)
	execute_url = listener.start_listener()

func _init_voice_companion() -> void:
	voice_ctrl = MotVoiceCompanionController.new()
	add_child(voice_ctrl)
	voice_ctrl.status_updated.connect(func(_online: bool, _summary: Dictionary):
		_refresh_voice_ui()
	)
	voice_ctrl.partial_subtitle_changed.connect(func(ptxt: String, mode_str: String):
		var tag := "按住说话" if mode_str == "push_to_talk" else "自由麦"
		_set_feedback("🎙 正在听 (%s)：「%s…」" % [tag, ptxt], false, mode_str)
	)
	voice_ctrl.utterance_committed.connect(_on_voice_utterance_committed)
	voice_ctrl.barge_in_triggered.connect(_on_voice_barge_in)
	voice_ctrl.tts_stop_outcome_changed.connect(_on_voice_stop_outcome)
	voice_ctrl.tts_speaking_changed.connect(func(_speaking: bool, _txt: String):
		_refresh_voice_ui()
	)
	_refresh_voice_ui()

func _input(event: InputEvent) -> void:
	if event is InputEventKey:
		var kev := event as InputEventKey
		if kev.keycode == KEY_F12 and kev.ctrl_pressed and kev.shift_pressed and not kev.alt_pressed and not kev.meta_pressed:
			get_viewport().set_input_as_handled()
			if kev.pressed and not kev.echo:
				_on_emergency_stop_pressed()
			return
		if kev.keycode == KEY_V and not kev.pressed and _key_v_ptt_active:
			_key_v_ptt_active = false
			_end_ptt_interaction()
			get_viewport().set_input_as_handled()
			return
		if kev.keycode == KEY_V and not kev.ctrl_pressed and not kev.alt_pressed and not kev.meta_pressed:
			if _cmd_input != null and _cmd_input.has_focus():
				return
			if kev.pressed and not kev.echo:
				if not _key_v_ptt_active:
					_key_v_ptt_active = true
					_begin_ptt_interaction()
				get_viewport().set_input_as_handled()

func _begin_ptt_interaction() -> void:
	if voice_ctrl == null:
		return
	if voice_ctrl.scene_reset_pending():
		_set_feedback("正在切换收音场景，请稍后重新按住说话", true)
		return
	if not voice_ctrl.online or voice_ctrl.interaction_mode == "off":
		_set_feedback("请先在麦克风菜单中开启收音" if voice_ctrl.online else VoiceStatus.OFFLINE_RECOVERY, true)
		return
	_ptt_stop_sent = sdk != null and (not sdk._in_flight_steps.is_empty() or voice_ctrl.tts_speaking)
	if _ptt_stop_sent:
		sdk.report_emergency_stop()
	voice_ctrl.start_push_to_talk()
	if voice_ctrl.ptt_held:
		_set_feedback(VoiceStatus.HOLD_PROMPT, false, "push_to_talk")
	_refresh_voice_ui()

func _end_ptt_interaction() -> void:
	if voice_ctrl == null:
		return
	if voice_ctrl.ptt_held:
		# Keep an existing partial visible until the final arrives.
		if _feedback_label != null and _feedback_label.text == VoiceStatus.HOLD_PROMPT:
			_set_feedback("本次按住说话已结束", false)
		voice_ctrl.stop_push_to_talk()
	_refresh_voice_ui()

func _on_voice_barge_in(reason: String) -> void:
	# A poll may report the interruption after the stop reply submitted a new goal.
	# Record the event, but do not stop the goal that superseded it.
	if voice_ctrl != null and voice_ctrl.barge_in_precedes_fast_commit:
		_append_log("⚡ [开口打断] 已静音，保留刚提交的新指令")
		return
	if sdk != null:
		sdk.report_emergency_stop()
		if reason == "push_to_talk":
			_ptt_stop_sent = true
	_set_feedback("⚡ 已开口打断伴玩播报与动作，正在听新指令…", false)
	_append_log("⚡ [开口打断] 已即时静音并截停旧伴玩动作队列")
	_refresh_voice_ui()

func _on_voice_utterance_committed(transcript: String, trigger_mode: String, asr_engine: String, barge_in: bool) -> void:
	var cleaned := transcript.strip_edges()
	if cleaned == "" or sdk == null:
		return
	if barge_in and trigger_mode == "push_to_talk" and not _ptt_stop_sent and voice_ctrl != null and voice_ctrl.dispatching_fast_ptt_commit:
		# Queue the stop before the new command even if poll events have not arrived yet.
		sdk.report_emergency_stop()
		_ptt_stop_sent = true
	sdk.attach_audio_segment({
		"modality": "voice",
		"interaction_mode": trigger_mode,
		"asr_engine": asr_engine,
		"barge_in": barge_in,
	}, false)
	var badge := "按住V" if trigger_mode == "push_to_talk" else "自由麦"
	_append_log("你 (🎙%s) ▸ %s" % [badge, cleaned])
	sdk.report_player_command(cleaned)
	_set_feedback("🎙 语音执行：" + cleaned, false)
	_refresh_voice_ui()

func _refresh_voice_ui() -> void:
	if _ptt_btn == null or voice_ctrl == null:
		return
	if VoiceStatus.retired(voice_ctrl, _live_feedback_mode):
		_set_feedback("本次收音已结束", false)
	if voice_ctrl.ptt_held:
		_set_button_visual(_ptt_btn, "🔴 松开发送...", PixelSkin.PTT_HELD)
	elif voice_ctrl.capturing and voice_ctrl.capture_mode == "push_to_talk":
		_set_button_visual(_ptt_btn, "等待识别…", PixelSkin.MUTED)
	elif voice_ctrl.capturing and voice_ctrl.capture_mode == "hands_free_vad":
		_set_button_visual(_ptt_btn, "🎙 正在听 (或按V)", PixelSkin.PTT_LISTENING)
	else:
		_set_button_visual(_ptt_btn, "🎙 按住说话 (V)", PixelSkin.PTT_IDLE)

	_vad_btn.disabled = not voice_ctrl.online
	if not voice_ctrl.online:
		_set_button_visual(_vad_btn, "未连接", PixelSkin.MUTED)
	elif voice_ctrl.interaction_mode == "off":
		_set_button_visual(_vad_btn, "麦克风关", PixelSkin.MUTED)
	elif voice_ctrl.hands_free_enabled:
		_set_button_visual(_vad_btn, "🟢 自由麦", PixelSkin.GREEN)
	else:
		_set_button_visual(_vad_btn, "⚪ 仅按V", PixelSkin.MUTED)

	if not voice_ctrl.tts_enabled:
		_set_button_visual(_tts_btn, "🔇 静音", PixelSkin.MUTED)
	elif voice_ctrl.tts_speaking:
		_set_button_visual(_tts_btn, "🔊 播报中", PixelSkin.TTS_SPEAKING)
	else:
		_set_button_visual(_tts_btn, "🔊 语音", PixelSkin.TTS_IDLE)

	if _voice_level_label != null:
		var bars := clampi(int(round(minf(voice_ctrl.mic_rms * 28.0, 1.0) * 8.0)), 0, 8)
		_set_label_visual(_voice_level_label, _VOICE_METER[bars], Color("#4ADE80") if voice_ctrl.capturing else Color("#38BDF8"))

	if _voice_status_label != null:
		var status := VoiceStatus.describe(voice_ctrl)
		_set_label_visual(_voice_status_label, status[0], status[1])

func _set_button_visual(btn: Button, txt: String, skin: MotTestbedTheme.PixelSkin) -> void:
	if btn.text != txt:
		btn.text = txt
	MotTestbedTheme.apply_pixel_skin(btn, skin)

func _set_label_visual(label: Label, txt: String, color: Color) -> void:
	if label.text != txt:
		label.text = txt
	if label.get_meta(&"_mot_visual_font_color", Color.TRANSPARENT) != color:
		label.set_meta(&"_mot_visual_font_color", color)
		label.add_theme_color_override(&"font_color", color)

func _is_any_test_running() -> bool:
	for r in [
		test_runner, memory_test_runner, chest_test_runner, minesweeper_test_runner,
		cipher_test_runner, gomoku_test_runner, blackjack_test_runner, extraction_test_runner,
		merchant_test_runner, lights_out_test_runner, hanoi_test_runner, card_24_test_runner,
		nim_test_runner, water_jugs_test_runner, connect_four_test_runner, expedition_test_runner
	]:
		if r != null and r.is_running:
			return true
	return false

func _init_automated_test_runner() -> void:
	test_runner = MotSokobanNLTestRunner.new()
	test_runner.shell = self
	add_child(test_runner)
	_wire_runner_signals(test_runner)

	memory_test_runner = MotMemoryNLTestRunner.new()
	memory_test_runner.shell = self
	add_child(memory_test_runner)
	_wire_runner_signals(memory_test_runner)

	chest_test_runner = MotChestNLTestRunner.new()
	chest_test_runner.shell = self
	add_child(chest_test_runner)
	_wire_runner_signals(chest_test_runner)

	minesweeper_test_runner = MotMinesweeperNLTestRunner.new()
	minesweeper_test_runner.shell = self
	add_child(minesweeper_test_runner)
	_wire_runner_signals(minesweeper_test_runner)

	cipher_test_runner = MotCipherNLTestRunner.new()
	cipher_test_runner.shell = self
	add_child(cipher_test_runner)
	_wire_runner_signals(cipher_test_runner)

	gomoku_test_runner = MotGomokuNLTestRunner.new()
	gomoku_test_runner.shell = self
	add_child(gomoku_test_runner)
	_wire_runner_signals(gomoku_test_runner)

	blackjack_test_runner = MotBlackjackNLTestRunner.new()
	blackjack_test_runner.shell = self
	add_child(blackjack_test_runner)
	_wire_runner_signals(blackjack_test_runner)

	extraction_test_runner = MotExtractionNLTestRunner.new()
	extraction_test_runner.shell = self
	add_child(extraction_test_runner)
	_wire_runner_signals(extraction_test_runner)

	merchant_test_runner = MotMerchantNLTestRunner.new()
	merchant_test_runner.shell = self
	add_child(merchant_test_runner)
	_wire_runner_signals(merchant_test_runner)

	lights_out_test_runner = MotLightsOutNLTestRunner.new()
	lights_out_test_runner.shell = self
	add_child(lights_out_test_runner)
	_wire_runner_signals(lights_out_test_runner)

	hanoi_test_runner = MotHanoiNLTestRunner.new()
	hanoi_test_runner.shell = self
	add_child(hanoi_test_runner)
	_wire_runner_signals(hanoi_test_runner)

	card_24_test_runner = MotCard24NLTestRunner.new()
	card_24_test_runner.shell = self
	add_child(card_24_test_runner)
	_wire_runner_signals(card_24_test_runner)

	nim_test_runner = MotNimNLTestRunner.new()
	nim_test_runner.shell = self
	add_child(nim_test_runner)
	_wire_runner_signals(nim_test_runner)

	water_jugs_test_runner = MotWaterJugsNLTestRunner.new()
	water_jugs_test_runner.shell = self
	add_child(water_jugs_test_runner)
	_wire_runner_signals(water_jugs_test_runner)

	connect_four_test_runner = MotConnectFourNLTestRunner.new()
	connect_four_test_runner.shell = self
	add_child(connect_four_test_runner)
	_wire_runner_signals(connect_four_test_runner)

	expedition_test_runner = MotExpeditionNLTestRunner.new()
	expedition_test_runner.shell = self
	add_child(expedition_test_runner)
	_wire_runner_signals(expedition_test_runner)

func _wire_runner_signals(runner: Node) -> void:
	runner.suite_started.connect(func(total: int):
		_test_summary_label.text = "正在执行自动测试 (0 / %d) ..." % total
		_test_summary_label.add_theme_color_override("font_color", Color("#FDE047"))
		_append_log("══ 开始执行 %d 项自然语言用例 ══" % total)
	)
	runner.case_started.connect(func(cidx: int, cdef: Dictionary):
		if cidx >= 0 and cidx < _case_row_labels.size():
			_case_row_labels[cidx].text = "▶  " + str(cdef["title"])
			_case_row_labels[cidx].add_theme_color_override("font_color", Color("#FDE047"))
		_append_log("[%s] %s" % [str(cdef["id"]), str(cdef["title"])])
	)
	runner.case_finished.connect(func(cidx: int, res: Dictionary):
		var ok := bool(res.get("passed", false))
		var sec := float(res.get("elapsed_sec", 0.0))
		if cidx >= 0 and cidx < _case_row_labels.size():
			_case_row_labels[cidx].text = "%s  %s (%.1fs)" % [
				"✓" if ok else "✗",
				str(res.get("title", "")),
				sec,
			]
			_case_row_labels[cidx].add_theme_color_override(
				"font_color",
				Color("#4ADE80") if ok else Color("#FB7185")
			)
		_append_log("%s [%s] %.1fs · %s" % [
			"✓ 通过" if ok else "✗ 失败",
			str(res.get("id", "")),
			sec,
			str(res.get("detail", "")),
		])
	)
	runner.suite_finished.connect(func(passed_cnt: int, total: int, _results: Array):
		var all_ok := (passed_cnt == total)
		_test_summary_label.text = "测试完成：通过 %d / %d" % [passed_cnt, total]
		_test_summary_label.add_theme_color_override(
			"font_color",
			Color("#4ADE80") if all_ok else Color("#FB7185")
		)
		_set_feedback("自动测试完成：通过 %d / %d" % [passed_cnt, total], not all_ok)
		_append_log("══ 自动测试汇总：通过 %d / %d ══" % [passed_cnt, total])
	)

func _current_game_id() -> String:
	var g := MotSceneRegistry.get_game(current_game_idx)
	return str(g.get("game_id", ""))

func _active_test_runner() -> Node:
	var gid := _current_game_id()
	if gid == "arcane_expedition":
		return expedition_test_runner
	if gid == "connect_four":
		return connect_four_test_runner
	if gid == "water_jugs":
		return water_jugs_test_runner
	if gid == "nim_stones":
		return nim_test_runner
	if gid == "card_24":
		return card_24_test_runner
	if gid == "hanoi_tower":
		return hanoi_test_runner
	if gid == "lights_out":
		return lights_out_test_runner
	if gid == "pixel_merchant":
		return merchant_test_runner
	if gid == "dungeon_extraction":
		return extraction_test_runner
	if gid == "blackjack":
		return blackjack_test_runner
	if gid == "gomoku":
		return gomoku_test_runner
	if gid == "rune_cipher":
		return cipher_test_runner
	if gid == "minesweeper":
		return minesweeper_test_runner
	if gid == "treasure_chest":
		return chest_test_runner
	if gid == "memory_match":
		return memory_test_runner
	if gid == "sokoban":
		return test_runner
	return null

func _stop_any_running_tests(abort_queue: bool) -> void:
	if test_runner != null and test_runner.is_running:
		test_runner.stop_run(abort_queue)
	if memory_test_runner != null and memory_test_runner.is_running:
		memory_test_runner.stop_run(abort_queue)
	if chest_test_runner != null and chest_test_runner.is_running:
		chest_test_runner.stop_run(abort_queue)
	if minesweeper_test_runner != null and minesweeper_test_runner.is_running:
		minesweeper_test_runner.stop_run(abort_queue)
	if cipher_test_runner != null and cipher_test_runner.is_running:
		cipher_test_runner.stop_run(abort_queue)
	if gomoku_test_runner != null and gomoku_test_runner.is_running:
		gomoku_test_runner.stop_run(abort_queue)
	if blackjack_test_runner != null and blackjack_test_runner.is_running:
		blackjack_test_runner.stop_run(abort_queue)
	if extraction_test_runner != null and extraction_test_runner.is_running:
		extraction_test_runner.stop_run(abort_queue)
	if merchant_test_runner != null and merchant_test_runner.is_running:
		merchant_test_runner.stop_run(abort_queue)
	if lights_out_test_runner != null and lights_out_test_runner.is_running:
		lights_out_test_runner.stop_run(abort_queue)
	if hanoi_test_runner != null and hanoi_test_runner.is_running:
		hanoi_test_runner.stop_run(abort_queue)
	if card_24_test_runner != null and card_24_test_runner.is_running:
		card_24_test_runner.stop_run(abort_queue)
	if nim_test_runner != null and nim_test_runner.is_running:
		nim_test_runner.stop_run(abort_queue)
	if water_jugs_test_runner != null and water_jugs_test_runner.is_running:
		water_jugs_test_runner.stop_run(abort_queue)
	if connect_four_test_runner != null and connect_four_test_runner.is_running:
		connect_four_test_runner.stop_run(abort_queue)
	if expedition_test_runner != null and expedition_test_runner.is_running:
		expedition_test_runner.stop_run(abort_queue)

func _get_active_suite_cases() -> Array:
	var gid := _current_game_id()
	if gid == "arcane_expedition":
		return MotExpeditionNLTestSuite.CASES
	if gid == "connect_four":
		return MotConnectFourNLTestSuite.CASES
	if gid == "water_jugs":
		return MotWaterJugsNLTestSuite.CASES
	if gid == "nim_stones":
		return MotNimNLTestSuite.CASES
	if gid == "card_24":
		return MotCard24NLTestSuite.CASES
	if gid == "hanoi_tower":
		return MotHanoiNLTestSuite.CASES
	if gid == "lights_out":
		return MotLightsOutNLTestSuite.CASES
	if gid == "pixel_merchant":
		return MotMerchantNLTestSuite.CASES
	if gid == "dungeon_extraction":
		return MotExtractionNLTestSuite.CASES
	if gid == "blackjack":
		return MotBlackjackNLTestSuite.CASES
	if gid == "gomoku":
		return MotGomokuNLTestSuite.CASES
	if gid == "rune_cipher":
		return MotCipherNLTestSuite.CASES
	if gid == "minesweeper":
		return MotMinesweeperNLTestSuite.CASES
	if gid == "treasure_chest":
		return MotChestNLTestSuite.CASES
	if gid == "memory_match":
		return MotMemoryNLTestSuite.CASES
	if gid == "sokoban":
		return MotSokobanNLTestSuite.CASES
	return []

func _rebuild_case_list_for_game(gid: String) -> void:
	if _case_list_vbox == null:
		return
	for child in _case_list_vbox.get_children():
		child.queue_free()
	_case_row_labels.clear()
	_case_run_btns.clear()

	var cases: Array = []
	if gid == "arcane_expedition":
		cases = MotExpeditionNLTestSuite.CASES
	elif gid == "connect_four":
		cases = MotConnectFourNLTestSuite.CASES
	elif gid == "water_jugs":
		cases = MotWaterJugsNLTestSuite.CASES
	elif gid == "nim_stones":
		cases = MotNimNLTestSuite.CASES
	elif gid == "card_24":
		cases = MotCard24NLTestSuite.CASES
	elif gid == "hanoi_tower":
		cases = MotHanoiNLTestSuite.CASES
	elif gid == "lights_out":
		cases = MotLightsOutNLTestSuite.CASES
	elif gid == "pixel_merchant":
		cases = MotMerchantNLTestSuite.CASES
	elif gid == "dungeon_extraction":
		cases = MotExtractionNLTestSuite.CASES
	elif gid == "blackjack":
		cases = MotBlackjackNLTestSuite.CASES
	elif gid == "gomoku":
		cases = MotGomokuNLTestSuite.CASES
	elif gid == "rune_cipher":
		cases = MotCipherNLTestSuite.CASES
	elif gid == "minesweeper":
		cases = MotMinesweeperNLTestSuite.CASES
	elif gid == "treasure_chest":
		cases = MotChestNLTestSuite.CASES
	elif gid == "memory_match":
		cases = MotMemoryNLTestSuite.CASES
	elif gid == "sokoban":
		cases = MotSokobanNLTestSuite.CASES
	if _tab_test_btn != null:
		_tab_test_btn.text = "自动用例 (%d)" % cases.size()
	if _run_all_tests_btn != null:
		_run_all_tests_btn.text = "▶ 全部运行 (%d)" % cases.size()
	if _test_summary_label != null:
		_test_summary_label.text = "点击 ▶ 运行全部 %d 个自然语言用例，或单测任意一项" % cases.size()
		_test_summary_label.add_theme_color_override("font_color", MotTestbedTheme.TEXT_MUTED)

	for ci in range(cases.size()):
		var cdef: Dictionary = cases[ci]
		var cmd_preview := str(cdef.get("command", ""))
		if cmd_preview == "" and cdef.has("turns"):
			var tarr: Array = cdef["turns"]
			var lines: Array[String] = []
			for ti in range(tarr.size()):
				lines.append("第%d轮：「%s」" % [ti + 1, str(tarr[ti].get("command", ""))])
			cmd_preview = "\n".join(lines)
		else:
			cmd_preview = "口语指令：「%s」" % cmd_preview

		var row_panel := PanelContainer.new()
		row_panel.add_theme_stylebox_override(
			"panel",
			MotTestbedTheme.make_pixel_card_box(MotTestbedTheme.BG_INSET, MotTestbedTheme.BORDER_CARD, 10, 6)
		)
		row_panel.tooltip_text = "%s\n期望结果：%s" % [cmd_preview, str(cdef.get("expect", ""))]
		_case_list_vbox.add_child(row_panel)

		var rh := HBoxContainer.new()
		rh.add_theme_constant_override("separation", 8)
		row_panel.add_child(rh)

		var rlbl := Label.new()
		rlbl.text = "·  " + str(cdef["title"])
		rlbl.size_flags_horizontal = Control.SIZE_EXPAND_FILL
		rlbl.clip_text = true
		rlbl.add_theme_font_size_override("font_size", 16)
		rlbl.add_theme_color_override("font_color", MotTestbedTheme.TEXT_BODY)
		rh.add_child(rlbl)
		_case_row_labels.append(rlbl)

		var rbtn := Button.new()
		rbtn.text = "测"
		rbtn.custom_minimum_size = Vector2(50, 30)
		rbtn.add_theme_font_size_override("font_size", 15)
		var bind_idx := ci
		rbtn.pressed.connect(func():
			var r := _active_test_runner()
			if r != null:
				r.run_single(bind_idx)
		)
		rh.add_child(rbtn)
		_case_run_btns.append(rbtn)

func _switch_sidebar_tab(show_tests: bool) -> void:
	_play_controls_box.visible = not show_tests
	_test_controls_box.visible = show_tests
	if not show_tests:
		MotTestbedTheme.style_pixel_button(_tab_play_btn, Color("#283655"), Color("#33446B"), Color("#1E2840"), Color("#7DD3FC"))
		MotTestbedTheme.style_pixel_button(_tab_test_btn, Color("#1A2133"), Color("#242E47"), Color("#151A29"), Color("#33415E"), MotTestbedTheme.TEXT_MUTED)
	else:
		MotTestbedTheme.style_pixel_button(_tab_test_btn, Color("#283655"), Color("#33446B"), Color("#1E2840"), Color("#7DD3FC"))
		MotTestbedTheme.style_pixel_button(_tab_play_btn, Color("#1A2133"), Color("#242E47"), Color("#151A29"), Color("#33415E"), MotTestbedTheme.TEXT_MUTED)

func _reset_case_row_badges() -> void:
	var cases := _get_active_suite_cases()
	for ci in range(mini(_case_row_labels.size(), cases.size())):
		var cdef: Dictionary = cases[ci]
		_case_row_labels[ci].text = "·  " + str(cdef["title"])
		_case_row_labels[ci].add_theme_color_override("font_color", MotTestbedTheme.TEXT_BODY)

func _on_game_selected(game_idx: int) -> void:
	_stop_any_running_tests(true)
	if game_idx == current_game_idx and active_scene != null:
		return
	_select_and_mount(game_idx, 0, false)

func _on_subscene_selected(scene_idx: int) -> void:
	_stop_any_running_tests(true)
	if scene_idx == current_scene_idx and active_scene != null:
		return
	_select_and_mount(current_game_idx, scene_idx, false)

func _step_subscene(delta_idx: int) -> void:
	_stop_any_running_tests(true)
	var total := MotSceneRegistry.scene_count(current_game_idx)
	if total <= 1:
		return
	var next_idx := posmod(current_scene_idx + delta_idx, total)
	_select_and_mount(current_game_idx, next_idx, false)

func _populate_subscene_dropdown(game_idx: int, selected_scene_idx: int) -> void:
	_subscene_selector.clear()
	var total := MotSceneRegistry.scene_count(game_idx)
	for si in range(total):
		var sc := MotSceneRegistry.get_scene(game_idx, si)
		_subscene_selector.add_item(str(sc.get("title", sc.get("scene_id", ""))), si)
	MotTestbedTheme.style_option_button(_subscene_selector)
	if total > 0:
		_subscene_selector.select(clampi(selected_scene_idx, 0, total - 1))
	_prev_scene_btn.disabled = total <= 1
	_next_scene_btn.disabled = total <= 1
	_update_subscene_navigation_labels()

func _update_subscene_navigation_labels() -> void:
	var total := _subscene_selector.item_count
	if total <= 1:
		_prev_scene_btn.tooltip_text = ""
		_next_scene_btn.tooltip_text = ""
		return
	var current := _subscene_selector.selected
	var prev_title := _subscene_selector.get_item_text(posmod(current - 1, total))
	var next_title := _subscene_selector.get_item_text(posmod(current + 1, total))
	_prev_scene_btn.tooltip_text = ("循环到最后一关：" if current == 0 else "上一关：") + prev_title
	_next_scene_btn.tooltip_text = ("循环到第一关：" if current == total - 1 else "下一关：") + next_title

func _select_and_mount(game_idx: int, scene_idx: int, force_rebuild_dropdown: bool) -> void:
	if MotSceneRegistry.game_count() == 0:
		return

	var target_game_idx := clampi(game_idx, 0, MotSceneRegistry.game_count() - 1)
	var total_scenes := MotSceneRegistry.scene_count(target_game_idx)
	if total_scenes == 0:
		return
	var target_scene_idx := clampi(scene_idx, 0, total_scenes - 1)
	var game_changed := (target_game_idx != current_game_idx) or force_rebuild_dropdown or not is_instance_valid(active_scene)

	var game_entry := MotSceneRegistry.get_game(target_game_idx)
	var scene_entry := MotSceneRegistry.get_scene(target_game_idx, target_scene_idx)
	var scene_path := str(scene_entry.get("scene_path", ""))
	var desired_slot := slot_override if slot_override != "" else str(game_entry.get("slot_id", "slot-mot-testbed"))
	var gid := str(game_entry.get("game_id", ""))

	# Validate the replacement before changing selection, voice input, or SDK state.
	var packed: PackedScene = null
	if not scene_path.is_empty() and ResourceLoader.exists(scene_path, "PackedScene"):
		packed = load(scene_path) as PackedScene
	var inst: Node = null
	if packed != null and packed.can_instantiate():
		inst = packed.instantiate()
	if not (inst is MotTestSceneBase):
		if inst != null:
			inst.free()
		if not is_instance_valid(active_scene):
			# Startup has no previous mounted scene; leave the requested game navigable.
			current_game_idx = target_game_idx
			current_scene_idx = target_scene_idx
			_game_selector.select(current_game_idx)
			_populate_subscene_dropdown(current_game_idx, current_scene_idx)
		else:
			_game_selector.select(current_game_idx)
			_subscene_selector.select(current_scene_idx)
		_set_feedback("场景加载失败: " + scene_path, true)
		return

	current_game_idx = target_game_idx
	current_scene_idx = target_scene_idx

	_game_selector.select(current_game_idx)
	if game_changed:
		_populate_subscene_dropdown(current_game_idx, current_scene_idx)
	else:
		_subscene_selector.select(current_scene_idx)
		_update_subscene_navigation_labels()

	var has_suite := (gid in ["sokoban", "memory_match", "treasure_chest", "minesweeper", "rune_cipher", "gomoku", "blackjack", "dungeon_extraction", "pixel_merchant", "lights_out", "hanoi_tower", "card_24", "nim_stones", "water_jugs", "connect_four", "arcane_expedition"])
	if game_changed and has_suite:
		_rebuild_case_list_for_game(gid)
	if _mode_bar != null:
		_mode_bar.visible = has_suite
		if not has_suite and _test_controls_box.visible:
			_switch_sidebar_tab(false)

	if active_scene != null and is_instance_valid(active_scene):
		_reset_scene_input()
		active_scene.queue_free()
		active_scene = null

	active_scene = inst as MotTestSceneBase
	active_scene.status_updated.connect(_on_scene_status_updated)
	active_scene.feedback_updated.connect(_set_feedback)
	active_scene.log_requested.connect(_append_log)
	active_scene.epoch_reset_requested.connect(_on_scene_epoch_reset_requested)
	_scene_mount.add_child(active_scene)

	if _hint_bar_label != null:
		if gid == "arcane_expedition":
			_hint_bar_label.text = "点击右侧面板推进回廊 / 远程调取冷仓药剂 / 饮药破盾讨伐"
		elif gid == "connect_four":
			_hint_bar_label.text = "点击任意列投下琥珀红棋（重力落至最底空位）"
		elif gid == "water_jugs":
			_hint_bar_label.text = "点击水瓶下方【装满 / 倒空 / 互倒】精确计量"
		elif gid == "nim_stones":
			_hint_bar_label.text = "悬停点击从上往下第 k 颗晶石一次取走 k 颗"
		elif gid == "card_24":
			_hint_bar_label.text = "点击左牌 → 点选运算符 (+ - × ÷) → 点击右牌合成"
		elif gid == "hanoi_tower":
			_hint_bar_label.text = "点击源柱提起柱顶圆环 · 再点击目标柱落下"
		elif gid == "lights_out":
			_hint_bar_label.text = "点击任意灯格或方向键+Space 翻转十字邻域"
		elif gid == "pixel_merchant":
			_hint_bar_label.text = "点击左侧地图城镇赶路 · 点击右侧柜台买卖"
		elif gid == "dungeon_extraction":
			_hint_bar_label.text = "WASD 移动 · Space/E 拾取 · Enter 登梯撤离"
		elif gid == "blackjack":
			_hint_bar_label.text = "手动出牌：点击牌桌底部【要牌 / 停牌 / 双倍】"
		elif gid == "gomoku":
			_hint_bar_label.text = "鼠标左键点击棋盘交叉点落黑子"
		elif gid == "rune_cipher":
			_hint_bar_label.text = "点击底部符文填入槽位 · 提交破译"
		elif gid == "minesweeper":
			_hint_bar_label.text = "鼠标左键翻开 · 右键(或顶部切换)插红旗"
		elif gid == "treasure_chest":
			_hint_bar_label.text = "鼠标点击宝箱开启 · 再点合上"
		elif gid == "memory_match":
			_hint_bar_label.text = "手动翻牌：点击背面卡牌；未配对的两张牌盖回后可继续"
		elif gid == "switch_maze":
			_hint_bar_label.text = "WASD 移动 · E 拉杆"
		elif gid == "sokoban":
			_hint_bar_label.text = "WASD / 方向键移动 · 将箱子推到目标格 · 卡住可点上方「重置」"
		else:
			_hint_bar_label.text = "WASD / 方向键移动"

	_rebuild_quick_commands(active_scene.get_quick_commands())

	if sdk != null and is_instance_valid(sdk) and desired_slot == active_slot_id:
		for exec_id in sdk._in_flight_steps.keys():
			sdk.cancel_in_flight_step(exec_id)
		sdk._capabilities.clear()
		sdk._signal_modules.clear()
		sdk._cold_catalog_modules.clear()
		sdk._actors.clear()
		sdk.current_epoch += 1
		sdk.current_rev = 0
		sdk._last_sent_methods.clear()
		sdk._last_sent_brief_digest = ""
		active_scene.register_g2a_capabilities(sdk)
		_append_log("▸ 切换至 " + str(scene_entry.get("title", "")))
		sdk.publish_capabilities_and_baseline(execute_url)
	else:
		_retire_current_sdk()
		active_slot_id = desired_slot
		sdk = G2AOriginSDK.new()
		sdk.slot_id = active_slot_id
		sdk.hub_origin_url = origin_url
		sdk.origin_token = _origin_token
		sdk.current_epoch = maxi(int(Time.get_unix_time_from_system()), int(_retired_slot_epochs.get(active_slot_id, 0)) + 1)
		add_child(sdk)

		listener.origin_sdk = sdk
		sdk.outbound_accepted.connect(_on_sdk_accepted)
		sdk.outbound_failed.connect(_on_sdk_failed)
		sdk.ai_chat_delivered.connect(_on_companion_chat)

		active_scene.register_g2a_capabilities(sdk)
		hub_connected = false
		_update_endpoint_pill("● 连接 " + _endpoint_short_name(), false)
		_append_log("▸ 进入 " + str(game_entry.get("title", "")) + " · " + str(scene_entry.get("title", "")))
		sdk.publish_capabilities_and_baseline(execute_url)
		sdk.report_player_presence(true, 1)

func _retire_current_sdk() -> void:
	if sdk == null or not is_instance_valid(sdk):
		sdk = null
		return
	var retiring := sdk
	_retired_slot_epochs[retiring.slot_id] = maxi(
		retiring.current_epoch, int(_retired_slot_epochs.get(retiring.slot_id, 0))
	)
	sdk = null
	if retiring.outbound_accepted.is_connected(_on_sdk_accepted):
		retiring.outbound_accepted.disconnect(_on_sdk_accepted)
	if retiring.outbound_failed.is_connected(_on_sdk_failed):
		retiring.outbound_failed.disconnect(_on_sdk_failed)
	if retiring.ai_chat_delivered.is_connected(_on_companion_chat):
		retiring.ai_chat_delivered.disconnect(_on_companion_chat)
	retiring.report_player_presence(false, 0)
	get_tree().create_timer(1.2).timeout.connect(func():
		if is_instance_valid(retiring):
			retiring.queue_free()
	)

func _rebuild_quick_commands(commands: Array) -> void:
	for child in _primary_quick_box.get_children():
		child.queue_free()
	for child in _secondary_quick_grid.get_children():
		child.queue_free()

	for item in commands:
		if typeof(item) != TYPE_DICTIONARY:
			continue
		var label_txt := str(item.get("label", item.get("command", ""))).strip_edges()
		var cmd_txt := str(item.get("command", label_txt)).strip_edges()
		if label_txt == "" or cmd_txt == "":
			continue
		var is_primary := bool(item.get("primary", false))
		var btn := Button.new()
		btn.text = label_txt
		btn.tooltip_text = "发送给伴玩：" + cmd_txt
		btn.size_flags_horizontal = Control.SIZE_EXPAND_FILL
		btn.custom_minimum_size = Vector2(0, 48 if is_primary else 42)
		if is_primary:
			btn.add_theme_font_size_override("font_size", 19)
			MotTestbedTheme.style_pixel_button(
				btn,
				Color("#15803D"),
				Color("#16A34A"),
				Color("#14532D"),
				Color("#4ADE80")
			)
			btn.pressed.connect(func(): _send_player_command(cmd_txt))
			_primary_quick_box.add_child(btn)
		else:
			btn.add_theme_font_size_override("font_size", 16)
			btn.clip_text = true
			btn.text_overrun_behavior = TextServer.OVERRUN_TRIM_ELLIPSIS
			btn.pressed.connect(func(): _send_player_command(cmd_txt))
			_secondary_quick_grid.add_child(btn)

func _send_player_command(raw_text: String, consume_draft: bool = false) -> void:
	var cleaned := raw_text.strip_edges()
	if cleaned == "" or sdk == null:
		return
	if sdk.player_event_delivery_needs_reconciliation():
		_set_feedback("文字指令未发送：上条指令送达状态未知，请先检查伴玩连接", true)
		return
	sdk.attach_audio_segment({}, false)
	_append_log("你 ▸ " + cleaned)
	_pending_text_request_id = "gd-text-%d-%d" % [get_instance_id(), Time.get_ticks_usec()]
	_pending_text_feedback = "正在发送：" + cleaned
	_set_feedback(_pending_text_feedback, false)
	if not sdk.report_player_command(cleaned, _pending_text_request_id):
		_pending_text_request_id = ""
		_set_feedback("文字指令未发送：请检查伴玩连接与授权", true)
		return
	if consume_draft and _cmd_input != null:
		_cmd_input.clear()
		_cmd_input.release_focus()

func _on_reset_scene_pressed() -> void:
	if active_scene == null:
		return
	active_scene.reset_scene()
	_advance_sdk_epoch("已重置本关")

func _on_scene_epoch_reset_requested(reason: String) -> void:
	_advance_sdk_epoch(reason if reason != "" else "已重置")

func _advance_sdk_epoch(reason: String) -> void:
	_reset_scene_input()
	if sdk == null:
		return
	sdk.advance_epoch()
	_append_log("↺ " + reason)

func _on_emergency_stop_pressed() -> void:
	_reset_scene_input()
	_stop_any_running_tests(true)
	if sdk != null:
		sdk.report_emergency_stop()
		_append_log("■ 已请求停止伴玩动作")
	if voice_ctrl == null:
		_set_feedback("已请求停止伴玩动作" if sdk != null else "没有可用的伴玩连接", true)
		return
	_voice_stop_feedback = "已请求停止播报"
	_set_feedback(_voice_stop_feedback, true)
	voice_ctrl.stop_tts()

func _on_voice_stop_outcome(state: String) -> void:
	if _voice_stop_feedback.is_empty() or _feedback_label == null or _feedback_label.text != _voice_stop_feedback:
		return
	match state:
		"pending":
			return
		"acknowledged":
			_set_feedback("语音服务已确认收到停止播报指令", false)
		"rejected":
			_set_feedback("语音服务拒绝了停止播报指令", true)
		"unknown":
			_set_feedback("停止播报尚未确认", true)
		_:
			return
	_voice_stop_feedback = ""

func _on_toggle_endpoint() -> void:
	if not _origin_token.is_empty():
		return
	_reset_scene_input()
	_stop_any_running_tests(true)
	if origin_url.ends_with(":19210"):
		origin_url = "http://127.0.0.1:19211"
	else:
		origin_url = "http://127.0.0.1:19210"
	if sdk == null:
		return
	sdk.hub_origin_url = origin_url
	hub_connected = false
	_update_endpoint_pill("● 切换 " + _endpoint_short_name(), false)
	sdk.publish_capabilities_and_baseline(execute_url)
	sdk.report_player_presence(true, 1)

func _on_sdk_accepted(_operation: String, req_id: String, _payload: Dictionary) -> void:
	if _operation == "origin.player_event" and _payload.get("kind") == "player_command" \
			and not req_id.is_empty() and req_id == _pending_text_request_id:
		_pending_text_request_id = ""
		if _feedback_label != null and _feedback_label.text == _pending_text_feedback:
			_set_feedback("伴玩服务已接收请求", false)
	if not hub_connected:
		hub_connected = true
		_update_endpoint_pill("● " + _endpoint_short_name(), true)
		_append_log("✓ 已连接 " + _endpoint_short_name())

func _on_sdk_failed(operation: String, req_id: String, payload: Dictionary, status: int, _transport: int) -> void:
	if operation == "origin.player_event" and payload.get("kind") == "player_command" \
			and req_id != "" and req_id == _pending_text_request_id:
		_pending_text_request_id = ""
		if _feedback_label != null and _feedback_label.text == _pending_text_feedback:
			_set_feedback("文字指令送达状态未知：请先检查伴玩连接，避免重复发送", true)
	hub_connected = false
	_update_endpoint_pill("○ 离线 " + _endpoint_short_name(), false)
	_append_log("! 连接失败 (%s %d)" % [operation, status])

func _on_companion_chat(_audience: String, text: String) -> void:
	_append_log("伴玩 ▸ " + text)
	var trimmed := text.strip_edges()
	if trimmed != "":
		if not _is_any_test_running():
			_set_feedback("伴玩：「%s」" % trimmed, false)
		if not trimmed.begins_with("⚡") and voice_ctrl != null and (not _is_any_test_running() or voice_tts_in_automated_tests):
			voice_ctrl.speak_companion_reply(trimmed, true)

func _on_scene_status_updated(text: String) -> void:
	if _status_bar_label != null:
		_status_bar_label.text = text

func _set_feedback(msg: String, is_blocked: bool, live_mode: String = "") -> void:
	_live_feedback_mode = live_mode
	if _feedback_label != null:
		_set_label_visual(_feedback_label, msg, Color("#FFE4E6") if is_blocked else Color("#E0F2FE"))
	if _feedback_panel != null:
		MotTestbedTheme.apply_feedback_card(_feedback_panel, is_blocked)

func _update_endpoint_pill(txt: String, ok: bool) -> void:
	if _endpoint_btn == null:
		return
	_set_button_visual(_endpoint_btn, txt, PixelSkin.GREEN if ok else PixelSkin.ENDPOINT_OFFLINE)

func _endpoint_short_name() -> String:
	if origin_url.ends_with(":19210"):
		return "平台 19210"
	if origin_url.ends_with(":19211"):
		return "终端 19211"
	return origin_url

func _append_log(line: String) -> void:
	print(line)
	if _log_box != null:
		_log_box.append_text(line + "\n")

func _reset_scene_input() -> void:
	_voice_stop_feedback = ""
	_pending_text_request_id = ""
	_key_v_ptt_active = false
	if is_instance_valid(voice_ctrl):
		voice_ctrl.reset_scene_input()
		if _live_feedback_mode != "":
			_set_feedback("本次收音已结束", false)
		_refresh_voice_ui()

func _cancel_scene_ptt() -> void:
	_key_v_ptt_active = false
	if is_instance_valid(voice_ctrl):
		voice_ctrl.cancel_push_to_talk()
		_refresh_voice_ui()

func _notification(what: int) -> void:
	if what == NOTIFICATION_WM_WINDOW_FOCUS_OUT:
		_cancel_scene_ptt()
	elif what == NOTIFICATION_WM_CLOSE_REQUEST:
		_cancel_scene_ptt()
		if sdk != null and is_instance_valid(sdk):
			sdk.report_player_presence(false, 0)
		if listener != null and is_instance_valid(listener):
			listener.stop_listener()
		get_tree().quit(0)
