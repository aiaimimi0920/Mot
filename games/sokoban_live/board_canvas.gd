extends Control
## Real-time 2D visual renderer for Sokoban with smooth push & physical bump animations.

var grid_w: int = 9
var grid_h: int = 8
var walls: Dictionary = {}
var goals: Dictionary = {}
var boxes: Dictionary = {}
var player_cell: Vector2i = Vector2i(4, 4)
var facing: Vector2i = Vector2i(0, -1)
var won: bool = false

# Animation state
var _anim_active: bool = false
var _anim_is_bump: bool = false
var _anim_elapsed: float = 0.0
var _anim_duration: float = 0.15
var _player_from: Vector2 = Vector2.ZERO
var _player_to: Vector2 = Vector2.ZERO
var _has_moving_box: bool = false
var _box_hidden_cell: Vector2i = Vector2i(-99, -99)
var _box_from: Vector2 = Vector2.ZERO
var _box_to: Vector2 = Vector2.ZERO
var _bump_dir: Vector2 = Vector2.ZERO
var _blocked_flash_cell: Vector2i = Vector2i(-99, -99)
var _blocked_flash_timer: float = 0.0
var _push_ring_cell: Vector2i = Vector2i(-99, -99)
var _push_ring_timer: float = 0.0
var _on_done: Callable = Callable()

func sync_board(w: int, h: int, w_dict: Dictionary, g_dict: Dictionary, b_dict: Dictionary, p_cell: Vector2i, is_won: bool) -> void:
	grid_w = maxi(w, 1)
	grid_h = maxi(h, 1)
	walls = w_dict.duplicate()
	goals = g_dict.duplicate()
	boxes = b_dict.duplicate()
	player_cell = p_cell
	won = is_won
	queue_redraw()

func play_move_anim(
	p_from: Vector2i,
	p_to: Vector2i,
	dir_vec: Vector2i,
	pushed: bool,
	b_from: Vector2i,
	b_to: Vector2i,
	done_cb: Callable
) -> void:
	facing = dir_vec
	_anim_active = true
	_anim_is_bump = false
	_anim_elapsed = 0.0
	_anim_duration = 0.14
	_player_from = Vector2(p_from)
	_player_to = Vector2(p_to)
	_has_moving_box = pushed
	if pushed:
		_box_hidden_cell = b_to
		_box_from = Vector2(b_from)
		_box_to = Vector2(b_to)
		_push_ring_cell = b_to
		_push_ring_timer = 0.35
	else:
		_box_hidden_cell = Vector2i(-99, -99)
	_on_done = done_cb
	queue_redraw()

func play_bump_anim(
	p_cell: Vector2i,
	dir_vec: Vector2i,
	has_front_box: bool,
	front_box_cell: Vector2i,
	blocked_cell: Vector2i,
	done_cb: Callable
) -> void:
	facing = dir_vec
	_anim_active = true
	_anim_is_bump = true
	_anim_elapsed = 0.0
	_anim_duration = 0.18
	_player_from = Vector2(p_cell)
	_bump_dir = Vector2(dir_vec)
	_has_moving_box = has_front_box
	if has_front_box:
		_box_hidden_cell = front_box_cell
		_box_from = Vector2(front_box_cell)
	else:
		_box_hidden_cell = Vector2i(-99, -99)
	_blocked_flash_cell = blocked_cell
	_blocked_flash_timer = 0.45
	_on_done = done_cb
	queue_redraw()

func _process(delta: float) -> void:
	var dirty := false
	if _blocked_flash_timer > 0.0:
		_blocked_flash_timer = maxf(0.0, _blocked_flash_timer - delta)
		dirty = true
	if _push_ring_timer > 0.0:
		_push_ring_timer = maxf(0.0, _push_ring_timer - delta)
		dirty = true
	if _anim_active:
		_anim_elapsed += delta
		dirty = true
		if _anim_elapsed >= _anim_duration:
			_anim_active = false
			_has_moving_box = false
			_box_hidden_cell = Vector2i(-99, -99)
			var cb := _on_done
			_on_done = Callable()
			queue_redraw()
			if cb.is_valid():
				cb.call()
			return
	if dirty:
		queue_redraw()

func _draw() -> void:
	var area: Vector2 = size
	draw_rect(Rect2(Vector2.ZERO, area), Color("#F4F7FB"), true)
	var pad: float = 20.0
	var tile: float = maxf(floorf(minf((area.x - pad * 2.0) / float(grid_w), (area.y - pad * 2.0) / float(grid_h))), 28.0)
	var board_px: Vector2 = Vector2(tile * float(grid_w), tile * float(grid_h))
	var origin: Vector2 = ((area - board_px) * 0.5).floor()

	# Floor & static tiles
	for y in range(grid_h):
		for x in range(grid_w):
			var c := Vector2i(x, y)
			var rect := Rect2(origin + Vector2(float(x), float(y)) * tile, Vector2(tile, tile))
			if walls.has(c):
				_draw_wall(rect)
			else:
				var checker := (x + y) % 2 == 0
				draw_rect(rect, Color("#FFFFFF") if checker else Color("#EEF3F9"), true)
				draw_rect(rect, Color("#E2E8F0"), false, 1.0)
				if goals.has(c):
					_draw_goal(rect, tile)

	# Blocked collision flash
	if _blocked_flash_timer > 0.0 and _blocked_flash_cell.x >= 0:
		var alpha: float = clampf(_blocked_flash_timer / 0.45, 0.0, 1.0) * 0.65
		var brect := Rect2(origin + Vector2(_blocked_flash_cell) * tile, Vector2(tile, tile))
		draw_rect(brect, Color(0.94, 0.27, 0.27, alpha), true)
		draw_rect(brect.grow(-2.0), Color(0.86, 0.15, 0.15, minf(alpha + 0.25, 1.0)), false, 3.0)

	# Static crates
	for b_key in boxes.keys():
		var b_cell: Vector2i = b_key
		if _anim_active and _has_moving_box and b_cell == _box_hidden_cell:
			continue
		var brect := Rect2(origin + Vector2(b_cell) * tile, Vector2(tile, tile))
		_draw_crate(brect, goals.has(b_cell))

	# Moving or bumping crate + player
	var p_draw_grid := Vector2(player_cell)
	if _anim_active:
		var t: float = clampf(_anim_elapsed / maxf(_anim_duration, 0.001), 0.0, 1.0)
		if _anim_is_bump:
			var lunge: float = sin(t * PI) * 0.28
			p_draw_grid = _player_from + _bump_dir * lunge
			if _has_moving_box:
				var b_grid: Vector2 = _box_from + _bump_dir * (lunge * 0.75)
				var mrect := Rect2(origin + b_grid * tile, Vector2(tile, tile))
				_draw_crate(mrect, goals.has(_box_hidden_cell))
		else:
			var eased: float = 1.0 - pow(1.0 - t, 3.0)
			p_draw_grid = _player_from.lerp(_player_to, eased)
			if _has_moving_box:
				var b_grid: Vector2 = _box_from.lerp(_box_to, eased)
				var mrect := Rect2(origin + b_grid * tile, Vector2(tile, tile))
				_draw_crate(mrect, goals.has(_box_hidden_cell))

	# Push ripple feedback ring on destination crate
	if _push_ring_timer > 0.0 and _push_ring_cell.x >= 0:
		var rt: float = 1.0 - (_push_ring_timer / 0.35)
		var center: Vector2 = origin + (Vector2(_push_ring_cell) + Vector2(0.5, 0.5)) * tile
		draw_arc(center, tile * (0.36 + rt * 0.22), 0.0, TAU, 32, Color(0.15, 0.65, 0.38, (1.0 - rt) * 0.75), 3.0)

	var prect := Rect2(origin + p_draw_grid * tile, Vector2(tile, tile))
	_draw_player(prect, tile)

	if won:
		var banner := Rect2(Vector2(origin.x, origin.y + board_px.y * 0.42), Vector2(board_px.x, 54.0))
		draw_rect(banner, Color(0.08, 0.50, 0.24, 0.92), true)
		var font := ThemeDB.fallback_font
		if font != null:
			draw_string(font, banner.position + Vector2(24.0, 34.0), "🎉 恭喜过关！所有箱子均已推入目标点！", HORIZONTAL_ALIGNMENT_CENTER, banner.size.x - 48.0, 20, Color.WHITE)

func _draw_wall(r: Rect2) -> void:
	draw_rect(r, Color("#94A3B8"), true)
	draw_rect(Rect2(r.position + Vector2(2, 2), r.size - Vector2(4, 6)), Color("#CBD5E1"), true)
	draw_rect(Rect2(r.position + Vector2(2, r.size.y - 4), Vector2(r.size.x - 4, 3)), Color("#64748B"), true)
	draw_rect(r, Color("#64748B"), false, 1.5)

func _draw_goal(r: Rect2, tile: float) -> void:
	var c := r.position + r.size * 0.5
	draw_circle(c, tile * 0.24, Color(0.13, 0.77, 0.37, 0.22))
	draw_arc(c, tile * 0.20, 0.0, TAU, 28, Color("#16A34A"), 2.5)
	draw_circle(c, tile * 0.07, Color("#16A34A"))

func _draw_crate(r: Rect2, on_goal: bool) -> void:
	var box_r := r.grow(-5.0)
	var outer_col := Color("#15803D") if on_goal else Color("#B45309")
	var inner_col := Color("#22C55E") if on_goal else Color("#F59E0B")
	var brace_col := Color("#DCFCE7") if on_goal else Color("#FEF3C7")
	# Drop shadow
	draw_rect(Rect2(box_r.position + Vector2(2, 3), box_r.size), Color(0.06, 0.09, 0.16, 0.16), true)
	draw_rect(box_r, outer_col, true)
	var plank := box_r.grow(-4.0)
	draw_rect(plank, inner_col, true)
	draw_line(plank.position, plank.position + plank.size, brace_col, 2.5)
	draw_line(Vector2(plank.end.x, plank.position.y), Vector2(plank.position.x, plank.end.y), brace_col, 2.5)
	draw_rect(plank, outer_col, false, 1.5)

func _draw_player(r: Rect2, tile: float) -> void:
	var c := r.position + r.size * 0.5
	var rad := tile * 0.32
	draw_circle(c + Vector2(1.5, 3.0), rad, Color(0.06, 0.09, 0.16, 0.18))
	draw_circle(c, rad, Color("#1D4ED8"))
	draw_circle(c - Vector2(rad * 0.15, rad * 0.18), rad * 0.78, Color("#3B82F6"))
	var dir_f := Vector2(facing)
	if dir_f.length_squared() < 0.1:
		dir_f = Vector2(0, -1)
	var perp := Vector2(-dir_f.y, dir_f.x)
	var eye1 := c + dir_f * (rad * 0.34) - perp * (rad * 0.26)
	var eye2 := c + dir_f * (rad * 0.34) + perp * (rad * 0.26)
	draw_circle(eye1, maxf(rad * 0.16, 2.5), Color.WHITE)
	draw_circle(eye2, maxf(rad * 0.16, 2.5), Color.WHITE)
	draw_circle(eye1 + dir_f * 1.3, maxf(rad * 0.08, 1.4), Color("#0F172A"))
	draw_circle(eye2 + dir_f * 1.3, maxf(rad * 0.08, 1.4), Color("#0F172A"))
