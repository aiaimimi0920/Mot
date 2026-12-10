extends Control
## Crisp 16-Bit Pixel-Art Gravity Connect-Four (`7 cols × 6 rows`) Renderer (`TEXTURE_FILTER_NEAREST`).
## Convention: `col = 1..7` left-to-right, `row = 1..6` BOTTOM-to-TOP (`row 1` = ground floor, `row 6` = top).
## Shows live gravity landing ghost disc when hovering any non-full column!

signal column_drop_requested(col: int)

const COLS := 7
const ROWS := 6

var grid: Array = [] # size 42, index `(r - 1) * 7 + (c - 1)` -> 0 empty, 1 player (Gold/Red), 2 rival (Cyan/Silver)
var game_status: String = "playing" # "playing" | "won" | "lost" | "draw"
var rival_name: String = "学徒棋手"
var player_turns: int = 0
var last_player_rc: Vector2i = Vector2i(-1, -1)
var last_rival_rc: Vector2i = Vector2i(-1, -1)
var win_cells: Array = [] # Array of [row, col]

var hover_col: int = 0
var _col_rects: Dictionary = {} # col (1..7) -> Rect2
var _anim_rc: Vector2i = Vector2i(-1, -1)
var _anim_timer: float = 0.0
var _on_anim_done: Callable = Callable()

func _ready() -> void:
	texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST
	mouse_filter = Control.MOUSE_FILTER_STOP
	grid.resize(ROWS * COLS)
	grid.fill(0)

func sync_board(
	flat_grid: Array,
	g_status: String,
	r_name: String,
	p_turns: int,
	p_rc: Vector2i,
	r_rc: Vector2i,
	w_line: Array
) -> void:
	grid = flat_grid.duplicate()
	game_status = g_status
	rival_name = r_name
	player_turns = p_turns
	last_player_rc = p_rc
	last_rival_rc = r_rc
	win_cells = w_line.duplicate(true)
	queue_redraw()

func cancel_active_anim() -> void:
	_anim_timer = 0.0
	_anim_rc = Vector2i(-1, -1)
	_on_anim_done = Callable()
	queue_redraw()

func play_drop_anim(rc: Vector2i, dur: float, done_cb: Callable) -> void:
	_anim_rc = rc
	_anim_timer = maxf(0.06, dur)
	_on_anim_done = done_cb
	queue_redraw()

func _process(delta: float) -> void:
	if _anim_timer > 0.0:
		_anim_timer = maxf(0.0, _anim_timer - delta)
		queue_redraw()
		if _anim_timer <= 0.0:
			_anim_rc = Vector2i(-1, -1)
			var cb := _on_anim_done
			_on_anim_done = Callable()
			if cb.is_valid():
				cb.call()

func _cell_at(r: int, c: int) -> int:
	if r < 1 or r > ROWS or c < 1 or c > COLS:
		return -1
	var idx := (r - 1) * COLS + (c - 1)
	return int(grid[idx]) if idx < grid.size() else 0

func _landing_row(c: int) -> int:
	for r: int in range(1, ROWS + 1):
		if _cell_at(r, c) == 0:
			return r
	return -1

func _is_win_cell(r: int, c: int) -> bool:
	for item: Variant in win_cells:
		var arr: Array = item as Array
		if arr.size() >= 2 and int(arr[0]) == r and int(arr[1]) == c:
			return true
	return false

func _gui_input(event: InputEvent) -> void:
	if game_status != "playing":
		return
	if event is InputEventMouseMotion:
		var hc := 0
		for c: int in range(1, COLS + 1):
			if _col_rects.has(c) and (_col_rects[c] as Rect2).has_point(event.position):
				hc = c
				break
		if hc != hover_col:
			hover_col = hc
			queue_redraw()
	elif event is InputEventMouseButton and event.button_index == MOUSE_BUTTON_LEFT and event.pressed:
		for c: int in range(1, COLS + 1):
			if _col_rects.has(c) and (_col_rects[c] as Rect2).has_point(event.position):
				column_drop_requested.emit(c)
				return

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
		"重力四子棋 7×6  ·  选列投子受重力落至该列最底空行（横/竖/斜连四子即胜）",
		HORIZONTAL_ALIGNMENT_LEFT,
		maxf(140.0, inner.size.x - 390.0),
		16,
		Color("#E2E8F0")
	)

	var vs_pill := Rect2(Vector2(inner.end.x - 368.0, inner.position.y + 11.0), Vector2(170.0, 32.0))
	draw_rect(vs_pill, Color("#182235"), true)
	draw_rect(vs_pill, Color("#F59E0B"), false, 2.0)
	draw_string(font_bold, Vector2(vs_pill.position.x, vs_pill.position.y + 22.0), "🔴 你 vs 🔵 %s" % rival_name, HORIZONTAL_ALIGNMENT_CENTER, vs_pill.size.x, 13, Color("#FDE68A"))

	var st_pill := Rect2(Vector2(inner.end.x - 188.0, inner.position.y + 11.0), Vector2(170.0, 32.0))
	var st_bg := Color("#122B22") if game_status == "won" else (Color("#2B1620") if game_status == "lost" else Color("#162338"))
	var st_bd := Color("#4ADE80") if game_status == "won" else (Color("#FB7185") if game_status == "lost" else Color("#38BDF8"))
	var st_tx := "★ 四子绝杀!" if game_status == "won" else ("✕ 对手四连" if game_status == "lost" else ("⏱ 回合: %d" % player_turns))
	draw_rect(st_pill, st_bg, true)
	draw_rect(st_pill, st_bd, false, 2.0)
	draw_string(font_bold, Vector2(st_pill.position.x, st_pill.position.y + 22.0), st_tx, HORIZONTAL_ALIGNMENT_CENTER, st_pill.size.x, 14, Color("#86EFAC") if game_status == "won" else (Color("#FECDD3") if game_status == "lost" else Color("#BAE6FD")))

	var avail_w := inner.size.x - 130.0
	var avail_h := inner.size.y - 146.0
	var cell_px := clampf(floorf(minf(avail_w / float(COLS), avail_h / float(ROWS))), 46.0, 82.0)
	var board_w := cell_px * float(COLS)
	var board_h := cell_px * float(ROWS)
	var ox := floorf(inner.position.x + (inner.size.x - board_w) * 0.5 + 14.0)
	var oy := floorf(inner.position.y + 72.0 + (avail_h - board_h) * 0.5)

	# Royal Blue Vertical Rack Frame
	var frame := Rect2(Vector2(ox - 12.0, oy - 12.0), Vector2(board_w + 24.0, board_h + 24.0))
	draw_rect(frame, Color("#172B52"), true)
	draw_rect(frame, Color("#3B82F6"), false, 3.0)

	_col_rects.clear()
	for c: int in range(1, COLS + 1):
		var cx := ox + float(c - 1) * cell_px
		_col_rects[c] = Rect2(Vector2(cx, oy - 32.0), Vector2(cell_px, board_h + 44.0))
		var is_hov: bool = (hover_col == c and game_status == "playing" and _landing_row(c) >= 1)
		if is_hov:
			draw_rect(Rect2(Vector2(cx + 2.0, oy), Vector2(cell_px - 4.0, board_h)), Color(0.22, 0.74, 0.97, 0.10), true)
		var hdr_txt := ("▼ %d列" % c) if is_hov else ("%d列" % c)
		draw_string(font_bold, Vector2(cx, oy - 18.0), hdr_txt, HORIZONTAL_ALIGNMENT_CENTER, cell_px, 14, Color("#FDE047") if is_hov else Color("#93C5FD"))

	# Row labels (Row 6 at top down to Row 1 at bottom!)
	for disp_idx: int in range(ROWS):
		var r := ROWS - disp_idx # 6, 5, 4, 3, 2, 1
		var ry := oy + float(disp_idx) * cell_px + cell_px * 0.5 + 5.0
		var r_lbl := "%d行(底)" % r if r == 1 else ("%d行" % r)
		draw_string(font_bold, Vector2(ox - 74.0, ry), r_lbl, HORIZONTAL_ALIGNMENT_RIGHT, 56.0, 12, Color("#94A3B8"))

	var hov_land_r := _landing_row(hover_col) if (hover_col >= 1 and game_status == "playing") else -1

	for disp_idx: int in range(ROWS):
		var r := ROWS - disp_idx
		for c: int in range(1, COLS + 1):
			var v := _cell_at(r, c)
			var center := Vector2(ox + (float(c) - 0.5) * cell_px, oy + (float(disp_idx) + 0.5) * cell_px)
			var rad := floorf(cell_px * 0.38)

			# Slot recessed socket
			draw_circle(center, rad + 2.0, Color("#0A0F1C"))

			if v == 1:
				draw_circle(center, rad, Color("#F59E0B"))
				draw_circle(center - Vector2(rad * 0.22, rad * 0.22), rad * 0.42, Color("#FEF08A"))
			elif v == 2:
				draw_circle(center, rad, Color("#38BDF8"))
				draw_circle(center - Vector2(rad * 0.22, rad * 0.22), rad * 0.42, Color("#E0F2FE"))
			elif c == hover_col and r == hov_land_r:
				# Landing ghost preview!
				draw_arc(center, rad - 1.0, 0.0, TAU, 24, Color("#FDE047"), 2.2)

			var rc_v := Vector2i(r, c)
			if _is_win_cell(r, c):
				draw_arc(center, rad + 3.0, 0.0, TAU, 28, Color("#4ADE80"), 3.2)
			elif rc_v == last_player_rc or rc_v == last_rival_rc:
				draw_arc(center, rad + 2.0, 0.0, TAU, 24, Color("#F8FAFC"), 2.0)

	var foot := "鼠标点击任意列投下琥珀红棋（1行在最底层，6行在最顶层） · 警惕勿在对手高空威胁列贸然垫脚！"
	if last_player_rc.x >= 1:
		var rv_str := ("  ⇄  %s投第%d列落 (%d,%d)" % [rival_name, last_rival_rc.y, last_rival_rc.x, last_rival_rc.y]) if last_rival_rc.x >= 1 else ""
		foot = "最近交锋：你投第%d列落 (%d,%d)%s" % [last_player_rc.y, last_player_rc.x, last_player_rc.y, rv_str]
	draw_string(font_reg, Vector2(inner.position.x, inner.end.y - 12.0), foot, HORIZONTAL_ALIGNMENT_CENTER, inner.size.x, 13, Color("#94A3B8"))
