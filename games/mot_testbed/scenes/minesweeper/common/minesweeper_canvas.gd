extends Control
## Crisp 16-Bit Pixel-Art 5x5 Minesweeper Board Renderer (`TEXTURE_FILTER_NEAREST`).
## Epistemic Redline: Only receives public `cell_states` ("hidden" | "flagged" | "revealed" | "exploded")
## and `visible_clues` (>=0 ONLY when `state == "revealed"`, `-1` otherwise). Never receives `_secret_mines`!

signal cell_left_clicked(row: int, col: int)
signal cell_right_clicked(row: int, col: int)
signal flag_mode_toggled()

const ROWS := 5
const COLS := 5
const TOTAL_CELLS := 25

const CLUE_COLORS := {
	0: Color("#475569"),
	1: Color("#38BDF8"),
	2: Color("#34D399"),
	3: Color("#FB7185"),
	4: Color("#C084FC"),
	5: Color("#FBBF24"),
	6: Color("#2DD4BF"),
	7: Color("#F472B6"),
	8: Color("#F8FAFC"),
}

var cell_states: Array[String] = []
var visible_clues: Array[int] = []
var total_mines: int = 4
var flagged_count: int = 0
var revealed_safe_count: int = 0
var total_safe_cells: int = 21
var game_status: String = "playing" # "playing" | "won" | "lost"
var touch_flag_mode: bool = false

var hover_idx: int = -1
var hover_mode_btn: bool = false
var _pop_idx: int = -1
var _pop_timer: float = 0.0
var _pop_duration: float = 0.16
var _on_anim_done: Callable = Callable()
var _cell_rects: Array[Rect2] = []
var _mode_btn_rect: Rect2 = Rect2()

func _ready() -> void:
	texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST
	mouse_filter = Control.MOUSE_FILTER_STOP
	cell_states.resize(TOTAL_CELLS)
	visible_clues.resize(TOTAL_CELLS)
	_cell_rects.resize(TOTAL_CELLS)
	for i in range(TOTAL_CELLS):
		cell_states[i] = "hidden"
		visible_clues[i] = -1
		_cell_rects[i] = Rect2()

func sync_board(
	states: Array[String],
	clues: Array[int],
	mines_total: int,
	flags_cnt: int,
	rev_safe: int,
	safe_total: int,
	status: String,
	is_flag_mode: bool
) -> void:
	for i in range(TOTAL_CELLS):
		var st := states[i] if i < states.size() else "hidden"
		cell_states[i] = st
		visible_clues[i] = clues[i] if (i < clues.size() and st == "revealed") else -1
	total_mines = mines_total
	flagged_count = flags_cnt
	revealed_safe_count = rev_safe
	total_safe_cells = safe_total
	game_status = status
	touch_flag_mode = is_flag_mode
	queue_redraw()

func cancel_active_anim() -> void:
	_pop_idx = -1
	_pop_timer = 0.0
	_on_anim_done = Callable()
	queue_redraw()

func play_cell_anim(idx: int, duration_sec: float, done_cb: Callable) -> void:
	_pop_idx = idx
	_pop_duration = maxf(0.04, duration_sec)
	_pop_timer = _pop_duration
	_on_anim_done = done_cb
	queue_redraw()

func _process(delta: float) -> void:
	if _pop_timer > 0.0:
		_pop_timer = maxf(0.0, _pop_timer - delta)
		queue_redraw()
		if _pop_timer <= 0.0:
			var cb := _on_anim_done
			_on_anim_done = Callable()
			if cb.is_valid():
				cb.call()

func _gui_input(event: InputEvent) -> void:
	if event is InputEventMouseMotion:
		var nh := _hit_test(event.position)
		var nm := _mode_btn_rect.has_point(event.position)
		if nh != hover_idx or nm != hover_mode_btn:
			hover_idx = nh
			hover_mode_btn = nm
			queue_redraw()
	elif event is InputEventMouseButton and event.pressed:
		if event.button_index == MOUSE_BUTTON_LEFT and _mode_btn_rect.has_point(event.position):
			flag_mode_toggled.emit()
			return
		var hit := _hit_test(event.position)
		if hit >= 0:
			var r := int(hit / COLS) + 1
			var c := (hit % COLS) + 1
			if event.button_index == MOUSE_BUTTON_RIGHT:
				cell_right_clicked.emit(r, c)
			elif event.button_index == MOUSE_BUTTON_LEFT:
				if touch_flag_mode:
					cell_right_clicked.emit(r, c)
				else:
					cell_left_clicked.emit(r, c)

func _hit_test(pos: Vector2) -> int:
	for i in range(TOTAL_CELLS):
		if _cell_rects[i].has_point(pos):
			return i
	return -1

func _draw() -> void:
	var vp := size
	if vp.x < 120.0 or vp.y < 120.0:
		return

	var pad := 16.0
	var inner := Rect2(Vector2(pad, pad), vp - Vector2(pad * 2.0, pad * 2.0))
	draw_rect(inner, Color("#0A0E17"), true)
	draw_rect(inner, Color("#26334D"), false, 2.0)

	var font_bold := MotTestbedTheme.semibold_font()
	var font_reg := MotTestbedTheme.regular_font()

	# Top Banner & Mine Counter Pill
	var status_tag := "推理排雷中（踩雷即败，闭格严格隐藏地雷）"
	var status_col := Color("#93C5FD")
	if game_status == "won":
		status_tag = "★ 排雷大捷！全部安全格已零失误揭开 ★"
		status_col = Color("#4ADE80")
	elif game_status == "lost":
		status_tag = "💥 误触暗雷爆炸！本局排雷失败（点顶部『重置』重来）"
		status_col = Color("#FB7185")

	draw_string(
		font_bold,
		Vector2(inner.position.x + 22.0, inner.position.y + 34.0),
		"像素扫雷 5×5  ·  " + status_tag,
		HORIZONTAL_ALIGNMENT_LEFT,
		-1,
		18,
		status_col
	)

	# Top-right Mode Toggle + Remaining Mines Pill
	var rem_est := total_mines - flagged_count
	var pill_rect := Rect2(Vector2(inner.end.x - 364.0, inner.position.y + 12.0), Vector2(168.0, 32.0))
	draw_rect(pill_rect, Color("#1E1624"), true)
	draw_rect(pill_rect, Color("#F43F5E"), false, 2.0)
	draw_string(
		font_bold,
		Vector2(pill_rect.position.x, pill_rect.position.y + 22.0),
		"暗雷余量: %d / %d" % [rem_est, total_mines],
		HORIZONTAL_ALIGNMENT_CENTER,
		pill_rect.size.x,
		15,
		Color("#FDA4AF")
	)

	_mode_btn_rect = Rect2(Vector2(inner.end.x - 184.0, inner.position.y + 12.0), Vector2(164.0, 32.0))
	var m_bg := Color("#3B1D2A") if touch_flag_mode else Color("#172842")
	if hover_mode_btn:
		m_bg = m_bg.lightened(0.12)
	var m_bd := Color("#FB7185") if touch_flag_mode else Color("#38BDF8")
	draw_rect(_mode_btn_rect, m_bg, true)
	draw_rect(_mode_btn_rect, m_bd, false, 2.0)
	draw_string(
		font_bold,
		Vector2(_mode_btn_rect.position.x, _mode_btn_rect.position.y + 22.0),
		"🚩 左键:插旗模式" if touch_flag_mode else "⛏ 左键:翻开模式",
		HORIZONTAL_ALIGNMENT_CENTER,
		_mode_btn_rect.size.x,
		15,
		Color("#FFE4E6") if touch_flag_mode else Color("#E0F2FE")
	)

	# Compute centered 5x5 grid layout with row/col coordinate headers
	var avail_w := inner.size.x - 120.0
	var avail_h := inner.size.y - 124.0
	var gap := 8.0
	var cell_sz := floorf(clampf(minf((avail_w - gap * 4.0) / 5.0, (avail_h - gap * 4.0) / 5.0), 52.0, 102.0))
	var board_px := cell_sz * 5.0 + gap * 4.0
	var start_x := floorf(inner.position.x + (inner.size.x - board_px) * 0.5 + 14.0)
	var start_y := floorf(inner.position.y + 62.0 + (avail_h - board_px) * 0.5)

	# Outer stone frame around grid
	var frame_rect := Rect2(Vector2(start_x - 12.0, start_y - 12.0), Vector2(board_px + 24.0, board_px + 24.0))
	draw_rect(frame_rect, Color("#111726"), true)
	draw_rect(frame_rect, Color("#2E3D5C"), false, 2.0)

	# Column headers C1..C5
	for c in range(COLS):
		var cx := start_x + float(c) * (cell_sz + gap)
		draw_string(
			font_bold,
			Vector2(cx, start_y - 18.0),
			"第%d列" % (c + 1),
			HORIZONTAL_ALIGNMENT_CENTER,
			cell_sz,
			14,
			Color("#64748B")
		)

	# Row headers R1..R5
	for r in range(ROWS):
		var ry := start_y + float(r) * (cell_sz + gap)
		draw_string(
			font_bold,
			Vector2(start_x - 66.0, ry + cell_sz * 0.5 + 6.0),
			"第%d行" % (r + 1),
			HORIZONTAL_ALIGNMENT_RIGHT,
			50.0,
			14,
			Color("#64748B")
		)

	var tex_hidden := MotPixelArt.get_tex("mine_tile_hidden")
	var tex_floor := MotPixelArt.get_tex("floor_a")
	var tex_flag := MotPixelArt.get_tex("mine_flag")
	var tex_exploded := MotPixelArt.get_tex("mine_exploded")

	for i in range(TOTAL_CELLS):
		var r := int(i / COLS)
		var c := i % COLS
		var pos := Vector2(start_x + float(c) * (cell_sz + gap), start_y + float(r) * (cell_sz + gap))
		if i == _pop_idx and _pop_timer > 0.0:
			var t := _pop_timer / maxf(_pop_duration, 0.01)
			pos.y -= sin(t * PI) * 5.0
		var rect := Rect2(pos, Vector2(cell_sz, cell_sz))
		_cell_rects[i] = rect

		var st := cell_states[i]
		var coord_tag := "(%d,%d)" % [r + 1, c + 1]

		if st == "hidden":
			if tex_hidden != null:
				draw_texture_rect(tex_hidden, rect, false)
			else:
				draw_rect(rect, Color("#243049"), true)
			if i == hover_idx and game_status == "playing":
				draw_rect(rect, Color(0.49, 0.83, 0.99, 0.16), true)
				draw_rect(rect, Color("#7DD3FC"), false, 2.0)
			draw_string(
				font_reg,
				Vector2(rect.position.x + 6.0, rect.position.y + 16.0),
				coord_tag,
				HORIZONTAL_ALIGNMENT_LEFT,
				-1,
				12,
				Color("#94A3B8")
			)
		elif st == "flagged":
			if tex_hidden != null:
				draw_texture_rect(tex_hidden, rect, false)
			draw_rect(rect, Color(0.55, 0.08, 0.20, 0.34), true)
			draw_rect(rect, Color("#FB7185"), false, 2.0)
			if tex_flag != null:
				var icon_sz := floorf(cell_sz * 0.58)
				var icon_pos := rect.position + Vector2((cell_sz - icon_sz) * 0.5, (cell_sz - icon_sz) * 0.5 + 4.0)
				draw_texture_rect(tex_flag, Rect2(icon_pos, Vector2(icon_sz, icon_sz)), false)
			draw_string(
				font_reg,
				Vector2(rect.position.x + 6.0, rect.position.y + 16.0),
				coord_tag,
				HORIZONTAL_ALIGNMENT_LEFT,
				-1,
				12,
				Color("#FDA4AF")
			)
		elif st == "exploded":
			draw_rect(rect, Color("#450A1A"), true)
			draw_rect(rect, Color("#F43F5E"), false, 3.0)
			if tex_exploded != null:
				var bsz := floorf(cell_sz * 0.68)
				var bpos := rect.position + Vector2((cell_sz - bsz) * 0.5, (cell_sz - bsz) * 0.5)
				draw_texture_rect(tex_exploded, Rect2(bpos, Vector2(bsz, bsz)), false)
		else: # "revealed"
			if tex_floor != null:
				draw_texture_rect(tex_floor, rect, false)
			else:
				draw_rect(rect, Color("#131A29"), true)
			draw_rect(rect, Color("#1E293B"), false, 1.0)
			var clue := visible_clues[i]
			if clue > 0:
				var ccol: Color = CLUE_COLORS.get(clue, Color.WHITE)
				draw_string(
					font_bold,
					Vector2(rect.position.x, rect.position.y + cell_sz * 0.5 + 12.0),
					str(clue),
					HORIZONTAL_ALIGNMENT_CENTER,
					cell_sz,
					32,
					ccol
				)
			else:
				var dot_rect := Rect2(rect.position + Vector2(cell_sz * 0.5 - 3.0, cell_sz * 0.5 - 3.0), Vector2(6.0, 6.0))
				draw_rect(dot_rect, Color("#243047"), true)
