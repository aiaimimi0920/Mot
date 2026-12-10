extends Control
## Crisp 16-Bit Pixel-Art Lights Out Matrix Renderer (`TEXTURE_FILTER_NEAREST`).
## Features live `+` cross-coupling hover preview, pulse animations on affected orthogonal neighbors,
## and full mouse + keyboard cursor interaction!

signal cell_toggled_by_user(row: int, col: int)

var grid_size: int = 3
var board: Array = [] # Array of Arrays of int (0 or 1), 0-indexed [r][c]
var lit_count: int = 0
var flips_used: int = 0
var remaining_flips: int = 6
var max_flips: int = 6
var last_toggled: Vector2i = Vector2i(-1, -1)

var hover_rc: Vector2i = Vector2i(-1, -1)
var cursor_rc: Vector2i = Vector2i(1, 1)
var _cell_rects: Dictionary = {} # "r_c" -> Rect2 (1-indexed r, c)

var _pulse_center: Vector2i = Vector2i(-1, -1)
var _pulse_timer: float = 0.0
var _pulse_duration: float = 0.12
var _on_anim_done: Callable = Callable()

func _ready() -> void:
	texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST
	mouse_filter = Control.MOUSE_FILTER_STOP
	focus_mode = Control.FOCUS_ALL

func sync_board(
	g_size: int,
	b_grid: Array,
	cur_lit: int,
	used: int,
	rem: int,
	cap: int,
	last_rc: Vector2i
) -> void:
	grid_size = maxi(2, g_size)
	board = b_grid.duplicate(true)
	lit_count = cur_lit
	flips_used = used
	remaining_flips = rem
	max_flips = maxi(cap, rem)
	last_toggled = last_rc
	cursor_rc = Vector2i(clampi(cursor_rc.x, 1, grid_size), clampi(cursor_rc.y, 1, grid_size))
	queue_redraw()

func cancel_active_anim() -> void:
	_pulse_timer = 0.0
	_pulse_center = Vector2i(-1, -1)
	_on_anim_done = Callable()
	queue_redraw()

func play_toggle_anim(center_rc: Vector2i, dur: float, done_cb: Callable) -> void:
	_pulse_center = center_rc
	_pulse_duration = maxf(0.06, dur)
	_pulse_timer = _pulse_duration
	_on_anim_done = done_cb
	queue_redraw()

func _process(delta: float) -> void:
	if _pulse_timer > 0.0:
		_pulse_timer = maxf(0.0, _pulse_timer - delta)
		queue_redraw()
		if _pulse_timer <= 0.0:
			_pulse_center = Vector2i(-1, -1)
			var cb := _on_anim_done
			_on_anim_done = Callable()
			if cb.is_valid():
				cb.call()

func _gui_input(event: InputEvent) -> void:
	if event is InputEventMouseMotion:
		var found := Vector2i(-1, -1)
		for r: int in range(1, grid_size + 1):
			for c: int in range(1, grid_size + 1):
				var k := "%d_%d" % [r, c]
				if _cell_rects.has(k) and (_cell_rects[k] as Rect2).has_point(event.position):
					found = Vector2i(r, c)
					break
		if found != hover_rc:
			hover_rc = found
			queue_redraw()
	elif event is InputEventMouseButton and event.button_index == MOUSE_BUTTON_LEFT and event.pressed:
		grab_focus()
		for r: int in range(1, grid_size + 1):
			for c: int in range(1, grid_size + 1):
				var k := "%d_%d" % [r, c]
				if _cell_rects.has(k) and (_cell_rects[k] as Rect2).has_point(event.position):
					cursor_rc = Vector2i(r, c)
					cell_toggled_by_user.emit(r, c)
					return

func _is_cross_neighbor(a: Vector2i, b: Vector2i) -> bool:
	if a.x < 1 or b.x < 1:
		return false
	return absi(a.x - b.x) + absi(a.y - b.y) <= 1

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

	draw_string(
		font_bold,
		Vector2(inner.position.x + 20.0, inner.position.y + 33.0),
		"熄灯矩阵 %d×%d  ·  点击一格同步翻转自身与上下左右十字邻格" % [grid_size, grid_size],
		HORIZONTAL_ALIGNMENT_LEFT,
		maxf(140.0, inner.size.x - 390.0),
		16,
		Color("#E2E8F0")
	)

	var total_cells := grid_size * grid_size
	var lit_pill := Rect2(Vector2(inner.end.x - 360.0, inner.position.y + 11.0), Vector2(162.0, 32.0))
	var solved: bool = (lit_count == 0)
	draw_rect(lit_pill, Color("#122B22") if solved else Color("#241F10"), true)
	draw_rect(lit_pill, Color("#4ADE80") if solved else Color("#FACC15"), false, 2.0)
	var lit_txt := "★ 全场熄灭!" if solved else ("💡 亮灯: %d / %d" % [lit_count, total_cells])
	draw_string(font_bold, Vector2(lit_pill.position.x, lit_pill.position.y + 22.0), lit_txt, HORIZONTAL_ALIGNMENT_CENTER, lit_pill.size.x, 14, Color("#86EFAC") if solved else Color("#FEF08A"))

	var flip_pill := Rect2(Vector2(inner.end.x - 188.0, inner.position.y + 11.0), Vector2(170.0, 32.0))
	var low_budget: bool = (remaining_flips <= 1 and not solved)
	draw_rect(flip_pill, Color("#2B1620") if low_budget else Color("#162338"), true)
	draw_rect(flip_pill, Color("#FB7185") if low_budget else Color("#38BDF8"), false, 2.0)
	draw_string(font_bold, Vector2(flip_pill.position.x, flip_pill.position.y + 22.0), "⚡ 剩余额度: %d/%d" % [remaining_flips, max_flips], HORIZONTAL_ALIGNMENT_CENTER, flip_pill.size.x, 14, Color("#FECDD3") if low_budget else Color("#BAE6FD"))

	# Compute square board layout centered in stage
	var avail_w := inner.size.x - 120.0
	var avail_h := inner.size.y - 142.0
	var gap := 10.0
	var max_side := minf(avail_w, avail_h)
	var cell_px := clampf(floorf((max_side - gap * float(grid_size - 1)) / float(grid_size)), 58.0, 112.0)
	var grid_px := cell_px * float(grid_size) + gap * float(grid_size - 1)

	var origin_x := floorf(inner.position.x + (inner.size.x - grid_px) * 0.5 + 12.0)
	var origin_y := floorf(inner.position.y + 62.0 + (avail_h - grid_px) * 0.5)

	var frame_rect := Rect2(Vector2(origin_x - 16.0, origin_y - 16.0), Vector2(grid_px + 32.0, grid_px + 32.0))
	draw_rect(frame_rect, Color("#11192B"), true)
	draw_rect(frame_rect, Color("#334566"), false, 2.5)

	# Row & Column coordinate headers
	for c: int in range(1, grid_size + 1):
		var cx := origin_x + float(c - 1) * (cell_px + gap)
		draw_string(font_bold, Vector2(cx, origin_y - 24.0), "%d列" % c, HORIZONTAL_ALIGNMENT_CENTER, cell_px, 13, Color("#94A3B8"))
	for r: int in range(1, grid_size + 1):
		var ry := origin_y + float(r - 1) * (cell_px + gap) + cell_px * 0.5 + 5.0
		draw_string(font_bold, Vector2(origin_x - 58.0, ry), "%d行" % r, HORIZONTAL_ALIGNMENT_RIGHT, 36.0, 13, Color("#94A3B8"))

	var tex_on := MotPixelArt.get_tex("lamp_on")
	var tex_off := MotPixelArt.get_tex("lamp_off")
	_cell_rects.clear()

	for r: int in range(1, grid_size + 1):
		var row_arr: Array = board[r - 1] if (r - 1) < board.size() else []
		for c: int in range(1, grid_size + 1):
			var is_lit: bool = (int(row_arr[c - 1]) == 1) if (c - 1) < row_arr.size() else false
			var rc := Vector2i(r, c)
			var crect := Rect2(
				Vector2(origin_x + float(c - 1) * (cell_px + gap), origin_y + float(r - 1) * (cell_px + gap)),
				Vector2(cell_px, cell_px)
			)
			_cell_rects["%d_%d" % [r, c]] = crect

			var is_hover_center: bool = (rc == hover_rc)
			var is_hover_cross: bool = (hover_rc.x >= 1 and _is_cross_neighbor(rc, hover_rc))
			var is_pulsing: bool = (_pulse_timer > 0.0 and _is_cross_neighbor(rc, _pulse_center))

			var bg_col := Color("#232A18") if is_lit else Color("#151D2E")
			if is_pulsing:
				bg_col = bg_col.lightened(0.22)
			elif is_hover_center:
				bg_col = bg_col.lightened(0.14)
			elif is_hover_cross:
				bg_col = bg_col.lightened(0.08)

			var bd_col := Color("#FACC15") if is_lit else Color("#2A3957")
			var bd_w := 2.0
			if is_pulsing:
				bd_col = Color("#38BDF8")
				bd_w = 3.0
			elif is_hover_center:
				bd_col = Color("#7DD3FC")
				bd_w = 2.8
			elif is_hover_cross:
				bd_col = Color("#38BDF8")
				bd_w = 2.0

			draw_rect(crect, bg_col, true)
			draw_rect(crect, bd_col, false, bd_w)

			# Subtle warm radial halo behind lit lamps
			if is_lit:
				var halo := Rect2(crect.position + Vector2(6.0, 6.0), crect.size - Vector2(12.0, 12.0))
				draw_rect(halo, Color(0.98, 0.85, 0.25, 0.09), true)

			var icon_sz := floorf(cell_px * 0.54)
			var icon_pos := Vector2(
				floorf(crect.position.x + (cell_px - icon_sz) * 0.5),
				floorf(crect.position.y + cell_px * 0.12)
			)
			var tex := tex_on if is_lit else tex_off
			if tex != null:
				draw_texture_rect(tex, Rect2(icon_pos, Vector2(icon_sz, icon_sz)), false)

			# Coordinate & state label at bottom of tile
			var coord_str := "(%d,%d) %s" % [r, c, "亮" if is_lit else "灭"]
			draw_string(
				font_bold if is_lit else font_reg,
				Vector2(crect.position.x, crect.end.y - 9.0),
				coord_str,
				HORIZONTAL_ALIGNMENT_CENTER,
				cell_px,
				12,
				Color("#FEF08A") if is_lit else Color("#64748B")
			)

			# Cross-linkage preview badge when hovered
			if is_hover_cross and remaining_flips > 0:
				var tag := "⊕点" if is_hover_center else "联动"
				draw_string(
					font_bold,
					Vector2(crect.position.x + 5.0, crect.position.y + 15.0),
					tag,
					HORIZONTAL_ALIGNMENT_LEFT,
					-1,
					11,
					Color("#7DD3FC")
				)

	# Bottom legend bar
	var footer_y := inner.end.y - 14.0
	var hint_txt := "悬停任意灯格可预览「十字联动翻转范围」 · 同一格翻转 2 次等于抵消还原"
	if last_toggled.x >= 1:
		hint_txt = "最近翻转: (%d,%d) 十字区  ·  已用 %d 步  ·  同一格翻转 2 次等于抵消还原" % [last_toggled.x, last_toggled.y, flips_used]
	draw_string(font_reg, Vector2(inner.position.x, footer_y), hint_txt, HORIZONTAL_ALIGNMENT_CENTER, inner.size.x, 13, Color("#94A3B8"))
