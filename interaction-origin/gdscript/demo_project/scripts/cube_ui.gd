extends VBoxContainer

signal command_requested(command: String)
signal turn_requested(move: String)
signal stop_requested
signal exit_requested

const BoardView = preload("cube_board.gd")
const DEFAULT_COMMAND := "复原魔方"

var command_input: LineEdit
var solve_button: Button
var stop_button: Button
var _manual_buttons: Array[Button] = []
var _connection: Label
var _stats: Label
var _mode: Label
var _board: BoardView
var _last_message: Label

func _ready() -> void:
	name = "Layout"
	set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	offset_left = 24
	offset_top = 12
	offset_right = -24
	offset_bottom = -12
	add_theme_constant_override("separation", 4)
	var title := _label("魔方实验室  /  RUBIK'S CUBE", Color("#e3efff"))
	title.add_theme_font_size_override("font_size", 25)
	_connection = _label("正在连接本机 Hub……", Color("#9db2cc"))
	_stats = _label("", Color("#9ce1c0"))
	_board = BoardView.new()
	add_child(_board)
	var notation := _label("U 上 · R 右 · F 前 · D 下 · L 左 · B 后  |  面对该面：无后缀顺时针 90°，' 逆时针，2 为 180°", Color("#9db2cc"))
	notation.add_theme_font_size_override("font_size", 13)
	var manual := GridContainer.new()
	manual.name = "Manual"
	manual.columns = 6
	manual.add_theme_constant_override("h_separation", 8)
	manual.add_theme_constant_override("v_separation", 4)
	add_child(manual)
	for suffix in ["", "'", "2"]:
		for face in ["U", "R", "F", "D", "L", "B"]:
			var move: String = face + suffix
			var button := _button(move, Color("#253d58"), 26)
			button.name = "Turn" + face + ("Prime" if suffix == "'" else suffix)
			button.size_flags_horizontal = Control.SIZE_EXPAND_FILL
			button.pressed.connect(func(): turn_requested.emit(move))
			manual.add_child(button)
			_manual_buttons.append(button)
	_mode = _label("使用上方 18 个按钮手动转动；也可只把目标交给独立 Agent。", Color("#9db2cc"))
	_mode.add_theme_font_size_override("font_size", 13)
	var commands := HBoxContainer.new()
	commands.name = "Commands"
	commands.add_theme_constant_override("separation", 10)
	add_child(commands)
	command_input = LineEdit.new()
	command_input.name = "CommandInput"
	command_input.text = DEFAULT_COMMAND
	command_input.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	commands.add_child(command_input)
	solve_button = _button("请求 Agent", Color("#356aa0"))
	solve_button.name = "RequestAgent"
	solve_button.disabled = true
	solve_button.pressed.connect(func(): command_requested.emit(command_input.text))
	commands.add_child(solve_button)
	stop_button = _button("紧急停止 / 手动接管", Color("#7d4351"))
	stop_button.name = "EmergencyStop"
	stop_button.disabled = true
	stop_button.pressed.connect(func(): stop_requested.emit())
	commands.add_child(stop_button)
	var footer := HBoxContainer.new()
	add_child(footer)
	_last_message = Label.new()
	_last_message.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_last_message.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	_last_message.add_theme_font_size_override("font_size", 13)
	_last_message.add_theme_color_override("font_color", Color("#b4c8e0"))
	footer.add_child(_last_message)
	var exit_button := _button("退出", Color("#33485f"), 30)
	exit_button.pressed.connect(func(): exit_requested.emit())
	footer.add_child(exit_button)

func show_world(snapshot: Dictionary, level: int) -> void:
	_board.show_faces(snapshot["faces"])
	_stats.text = "关卡 %d   ·   已转动 %d 步   ·   %s" % [
		level, snapshot["moves"], "六面已复原！" if snapshot["solved"] else "目标：复原魔方",
	]

func show_connection(text: String) -> void:
	_connection.text = text

func show_message(text: String) -> void:
	_last_message.text = text

func show_controls(can_request: bool, can_stop: bool, ai_mode: bool, can_turn: bool) -> void:
	solve_button.disabled = not can_request
	stop_button.disabled = not can_stop
	command_input.editable = can_request
	for button in _manual_buttons:
		button.disabled = not can_turn
	_mode.text = "Agent 正在操作；手动按钮已锁定。可随时紧急停止后接管。" if ai_mode else "使用上方 18 个按钮手动转动；也可只把目标交给独立 Agent。"

func _label(text: String, color: Color) -> Label:
	var label := Label.new()
	label.text = text
	label.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	label.add_theme_color_override("font_color", color)
	add_child(label)
	return label

func _button(text: String, color: Color, height: int = 36) -> Button:
	var button := Button.new()
	button.text = text
	button.custom_minimum_size.y = height
	button.focus_mode = Control.FOCUS_NONE
	var style := StyleBoxFlat.new()
	style.bg_color = color
	style.set_corner_radius_all(6)
	style.content_margin_left = 12
	style.content_margin_right = 12
	button.add_theme_stylebox_override("normal", style)
	return button
