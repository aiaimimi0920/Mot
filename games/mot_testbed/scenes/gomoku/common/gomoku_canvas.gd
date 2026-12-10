extends Control
## Crisp 16-Bit Pixel-Art 9x9 Gomoku Board Renderer (`TEXTURE_FILTER_NEAREST`).
## Draws a classic pixel wood-and-slate 9x9 Goban with star points, coordinate headers,
## obsidian-azure Black stones (Player), ivory-pearl White stones (Rival NPC), last-move markers, and winning-5 glow!

signal intersection_clicked(row: int, col: int)

const N := 9
const STAR_POINTS := [
	Vector2i(3, 3), Vector2i(3, 7),
	Vector2i(5, 5),
	Vector2i(7, 3), Vector2i(7, 7),
]

var grid: Array[int] = [] # 0 = empty, 1 = Black (Player), 2 = White (Rival)
var last_black: Vector2i = Vector2i(-1, -1)
var last_white: Vector2i = Vector2i(-1, -1)
var win_line: Array = [] # Array of [r, c]
var game_status: String = "playing" # "playing" | "won" | "lost" | "draw"
var rival_label: String = "守擂棋师"
var move_count: int = 0

var hover_rc: Vector2i = Vector2i(-1, -1)
var _pop_rc: Vector2i = Vector2i(-1, -1)
var _pop_timer: float = 0.0
var _pop_duration: float = 0.14
var _on_anim_done: Callable = Callable()

var _board_origin: Vector2 = Vector2.ZERO
var _pitch: float = 48.0

func _ready() -> void:
	texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST
	mouse_filter = Control.MOUSE_FILTER_STOP
	grid.resize(N * N)
	grid.fill(0)

func sync_goban(
	cells: Array[int],
	l_black: Vector2i,
	l_white: Vector2i,
	w_line: Array,
	status: String,
	r_label: String,
	moves_cnt: int
) -> void:
	for i in range(N * N):
		grid[i] = cells[i] if i < cells.size() else 0
	last_black = l_black
	last_white = l_white
	win_line = w_line.duplicate(true)
	game_status = status
	rival_label = r_label
	move_count = moves_cnt
	queue_redraw()

func cancel_active_anim() -> void:
	_pop_rc = Vector2i(-1, -1)
	_pop_timer = 0.0
	_on_anim_done = Callable()
	queue_redraw()

func play_stone_anim(rc: Vector2i, dur: float, done_cb: Callable) -> void:
	_pop_rc = rc
	_pop_duration = maxf(0.06, dur)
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
		var nh := _hit_intersection(event.position)
		if nh != hover_rc:
			hover_rc = nh
			queue_redraw()
	elif event is InputEventMouseButton and event.button_index == MOUSE_BUTTON_LEFT and event.pressed:
		if game_status != "playing":
			return
		var hit := _hit_intersection(event.position)
		if hit.x >= 1 and hit.y >= 1:
			intersection_clicked.emit(hit.x, hit.y)

func _hit_intersection(pos: Vector2) -> Vector2i:
	if _pitch <= 10.0:
		return Vector2i(-1, -1)
	var rel := pos - _board_origin
	var c := int(roundf(rel.x / _pitch)) + 1
	var r := int(roundf(rel.y / _pitch)) + 1
	if r < 1 or r > N or c < 1 or c > N:
		return Vector2i(-1, -1)
	var center := _board_origin + Vector2(float(c - 1) * _pitch, float(r - 1) * _pitch)
	if pos.distance_to(center) <= _pitch * 0.46:
		return Vector2i(r, c)
	return Vector2i(-1, -1)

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

	var banner := "五子棋 9×9 对弈  ·  你执黑子 (●) vs %s执白子 (○) — 先连五子者胜" % rival_label
	var bcol := Color("#E2E8F0")
	if game_status == "won":
		banner = "★ 五子连珠！执黑战胜%s ★" % rival_label
		bcol = Color("#4ADE80")
	elif game_status == "lost":
		banner = "✕ 白棋率先连成五子！本局落败（点顶部『重置』再战）"
		bcol = Color("#FB7185")
	elif game_status == "draw":
		banner = "═ 棋盘落满平局 ═"
		bcol = Color("#FDE047")

	draw_string(
		font_bold,
		Vector2(inner.position.x + 22.0, inner.position.y + 34.0),
		banner,
		HORIZONTAL_ALIGNMENT_LEFT,
		-1,
		17,
		bcol
	)

	var pill := Rect2(Vector2(inner.end.x - 178.0, inner.position.y + 12.0), Vector2(158.0, 32.0))
	draw_rect(pill, Color("#17233A"), true)
	draw_rect(pill, Color("#38BDF8"), false, 2.0)
	draw_string(
		font_bold,
		Vector2(pill.position.x, pill.position.y + 22.0),
		"总手数: %d 手" % move_count,
		HORIZONTAL_ALIGNMENT_CENTER,
		pill.size.x,
		15,
		Color("#BAE6FD")
	)

	# Compute centered 9x9 Goban wooden/amber-slate board
	var avail_w := inner.size.x - 130.0
	var avail_h := inner.size.y - 126.0
	var span := minf(avail_w, avail_h)
	_pitch = floorf(clampf(span / float(N - 1 + 1.2), 36.0, 62.0))
	var grid_px := _pitch * float(N - 1)
	_board_origin = Vector2(
		floorf(inner.position.x + (inner.size.x - grid_px) * 0.5 + 10.0),
		floorf(inner.position.y + 66.0 + (avail_h - grid_px) * 0.5)
	)

	var margin_px := floorf(_pitch * 0.72)
	var wood_rect := Rect2(_board_origin - Vector2(margin_px, margin_px), Vector2(grid_px + margin_px * 2.0, grid_px + margin_px * 2.0))
	# Warm dark walnut-amber pixel board slab (harmonizes with dark theme while clearly reading as a classic Goban!)
	draw_rect(wood_rect, Color("#2B2118"), true)
	draw_rect(wood_rect, Color("#855E34"), false, 3.0)
	var inner_trim := Rect2(wood_rect.position + Vector2(4, 4), wood_rect.size - Vector2(8, 8))
	draw_rect(inner_trim, Color("#4D3824"), false, 1.0)

	# Coordinate headers 1..9
	for i in range(N):
		var gx := _board_origin.x + float(i) * _pitch
		var gy := _board_origin.y + float(i) * _pitch
		draw_string(
			font_bold,
			Vector2(gx - 18.0, wood_rect.position.y - 8.0),
			"%d列" % (i + 1),
			HORIZONTAL_ALIGNMENT_CENTER,
			36.0,
			13,
			Color("#94A3B8")
		)
		draw_string(
			font_bold,
			Vector2(wood_rect.position.x - 46.0, gy + 5.0),
			"%d行" % (i + 1),
			HORIZONTAL_ALIGNMENT_RIGHT,
			38.0,
			13,
			Color("#94A3B8")
		)

	# Grid lines
	var line_col := Color("#785836")
	for i in range(N):
		var offset := float(i) * _pitch
		draw_line(
			Vector2(_board_origin.x, _board_origin.y + offset),
			Vector2(_board_origin.x + grid_px, _board_origin.y + offset),
			line_col,
			2.0 if (i == 0 or i == N - 1) else 1.5
		)
		draw_line(
			Vector2(_board_origin.x + offset, _board_origin.y),
			Vector2(_board_origin.x + offset, _board_origin.y + grid_px),
			line_col,
			2.0 if (i == 0 or i == N - 1) else 1.5
		)

	# Star points (天元 & 四星)
	for sp: Vector2i in STAR_POINTS:
		var sp_pos := _board_origin + Vector2(float(sp.y - 1) * _pitch, float(sp.x - 1) * _pitch)
		draw_rect(Rect2(sp_pos - Vector2(4, 4), Vector2(8, 8)), Color("#C28E52"), true)

	# Hover preview for empty intersection
	if game_status == "playing" and hover_rc.x >= 1 and hover_rc.y >= 1:
		var hidx := (hover_rc.x - 1) * N + (hover_rc.y - 1)
		if grid[hidx] == 0:
			var hpos := _board_origin + Vector2(float(hover_rc.y - 1) * _pitch, float(hover_rc.x - 1) * _pitch)
			var hsz := floorf(_pitch * 0.66)
			draw_rect(Rect2(hpos - Vector2(hsz * 0.5, hsz * 0.5), Vector2(hsz, hsz)), Color(0.22, 0.74, 0.97, 0.25), true)
			draw_rect(Rect2(hpos - Vector2(hsz * 0.5, hsz * 0.5), Vector2(hsz, hsz)), Color("#38BDF8"), false, 2.0)

	# Winning 5-stone highlight beam
	if win_line.size() >= 2:
		var p0_arr: Array = win_line[0]
		var p1_arr: Array = win_line[win_line.size() - 1]
		var wp0 := _board_origin + Vector2(float(int(p0_arr[1]) - 1) * _pitch, float(int(p0_arr[0]) - 1) * _pitch)
		var wp1 := _board_origin + Vector2(float(int(p1_arr[1]) - 1) * _pitch, float(int(p1_arr[0]) - 1) * _pitch)
		var beam_col := Color("#4ADE80") if game_status == "won" else Color("#FB7185")
		draw_line(wp0, wp1, beam_col, 6.0)

	# Stones
	var tex_b := MotPixelArt.get_tex("gomoku_black")
	var tex_w := MotPixelArt.get_tex("gomoku_white")
	var stone_sz := floorf(_pitch * 0.84)

	for r in range(1, N + 1):
		for c in range(1, N + 1):
			var v := grid[(r - 1) * N + (c - 1)]
			if v == 0:
				continue
			var center := _board_origin + Vector2(float(c - 1) * _pitch, float(r - 1) * _pitch)
			if Vector2i(r, c) == _pop_rc and _pop_timer > 0.0:
				var t := _pop_timer / maxf(_pop_duration, 0.01)
				center.y -= sin(t * PI) * 5.0
			var srect := Rect2(center - Vector2(stone_sz * 0.5, stone_sz * 0.5), Vector2(stone_sz, stone_sz))
			var stex := tex_b if v == 1 else tex_w
			if stex != null:
				draw_texture_rect(stex, srect, false)
			else:
				draw_circle(center, stone_sz * 0.42, Color("#0F172A") if v == 1 else Color("#F8FAFC"))

			# Highlight winning stones & last move pips
			var is_win_stone := false
			for item in win_line:
				if typeof(item) == TYPE_ARRAY and item.size() == 2 and int(item[0]) == r and int(item[1]) == c:
					is_win_stone = true
					break
			if is_win_stone:
				var wcol := Color("#4ADE80") if v == 1 else Color("#FB7185")
				draw_rect(Rect2(srect.position - Vector2(2, 2), srect.size + Vector2(4, 4)), wcol, false, 2.5)
			elif v == 1 and last_black == Vector2i(r, c):
				draw_rect(Rect2(center - Vector2(4, 4), Vector2(8, 8)), Color("#38BDF8"), true)
			elif v == 2 and last_white == Vector2i(r, c):
				draw_rect(Rect2(center - Vector2(4, 4), Vector2(8, 8)), Color("#F43F5E"), true)

	# Legend footer inside inner box
	draw_string(
		font_reg,
		Vector2(inner.position.x + 22.0, inner.end.y - 14.0),
		"● 黑子(你 / 伴玩) 蓝点=最新一手    ·    ○ 白子(%s) 红点=对手最新应手" % rival_label,
		HORIZONTAL_ALIGNMENT_LEFT,
		-1,
		14,
		Color("#64748B")
	)
