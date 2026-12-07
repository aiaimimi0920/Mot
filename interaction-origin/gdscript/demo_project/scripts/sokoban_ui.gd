extends VBoxContainer

signal command_requested(command: String)
signal stop_requested
signal exit_requested

const BoardView = preload("sokoban_board.gd")
const DEFAULT_COMMAND := "请把所有箱子推到目标点，完成推箱子关卡"

var command_input: LineEdit
var solve_button: Button
var stop_button: Button
var _connection: Label
var _stats: Label
var _mode: Label
var _board: BoardView
var _last_message: Label

func _ready() -> void:
	name = "Layout"
	set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	offset_left = 24
	offset_top = 18
	offset_right = -24
	offset_bottom = -18
	add_theme_constant_override("separation", 9)
	var title := Label.new()
	title.text = "推箱子实验室  /  SOKOBAN"
	title.add_theme_font_size_override("font_size", 25)
	title.add_theme_color_override("font_color", Color("#e3efff"))
	add_child(title)
	_connection = _label("正在连接本机 Hub……", Color("#9db2cc"))
	_stats = _label("", Color("#9ce1c0"))
	_board = BoardView.new()
	add_child(_board)
	_mode = _label("方向键 / WASD 手动移动；蓝色为玩家，木箱推到绿色目标点。", Color("#9db2cc"))
	var command_row := HBoxContainer.new()
	command_row.name = "Commands"
	command_row.add_theme_constant_override("separation", 10)
	add_child(command_row)
	command_input = LineEdit.new()
	command_input.name = "CommandInput"
	command_input.text = DEFAULT_COMMAND
	command_input.placeholder_text = "告诉独立 Agent 你的目标"
	command_input.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	command_row.add_child(command_input)
	solve_button = _button("请求 Agent", Color("#356aa0"))
	solve_button.name = "RequestAgent"
	solve_button.disabled = true
	solve_button.pressed.connect(func(): command_requested.emit(command_input.text))
	command_row.add_child(solve_button)
	stop_button = _button("紧急停止 / 手动接管", Color("#7d4351"))
	stop_button.name = "EmergencyStop"
	stop_button.disabled = true
	stop_button.pressed.connect(func(): stop_requested.emit())
	command_row.add_child(stop_button)
	var footer := HBoxContainer.new()
	add_child(footer)
	_last_message = Label.new()
	_last_message.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_last_message.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	_last_message.add_theme_color_override("font_color", Color("#b4c8e0"))
	footer.add_child(_last_message)
	var exit_button := _button("退出", Color("#33485f"))
	exit_button.pressed.connect(func(): exit_requested.emit())
	footer.add_child(exit_button)

func show_world(snapshot: Dictionary, level: int) -> void:
	_board.show_board(snapshot["board"])
	_stats.text = "关卡 %d   ·   移动 %d 步   ·   推箱 %d 次   ·   %s" % [
		level, snapshot["moves"], snapshot["pushes"], "全部目标已完成！" if snapshot["won"] else "把所有箱子推到目标点",
	]

func show_connection(message: String) -> void:
	_connection.text = message

func show_message(message: String) -> void:
	_last_message.text = message

func show_controls(can_request: bool, can_stop: bool, ai_mode: bool) -> void:
	solve_button.disabled = not can_request
	stop_button.disabled = not can_stop
	command_input.editable = can_request
	_mode.text = "Agent 正在操作；手动移动已锁定。可随时紧急停止后接管。" if ai_mode else "方向键 / WASD 手动移动；输入框内打字不会移动玩家。"

func _label(text: String, color: Color) -> Label:
	var label := Label.new()
	label.text = text
	label.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	label.add_theme_color_override("font_color", color)
	add_child(label)
	return label

func _button(text: String, color: Color) -> Button:
	var button := Button.new()
	button.text = text
	button.custom_minimum_size.y = 38
	button.focus_mode = Control.FOCUS_NONE
	var style := StyleBoxFlat.new()
	style.bg_color = color
	style.set_corner_radius_all(7)
	style.content_margin_left = 14
	style.content_margin_right = 14
	button.add_theme_stylebox_override("normal", style)
	return button
