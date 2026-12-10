extends Control
## Crisp 16-Bit Pixel-Art 2D Renderer for Sokoban (`TEXTURE_FILTER_NEAREST`).
## Uses integer-multiple tile scaling, subtle idle sprite bobbing, continuous-glide stepping, and bump recoil.

var grid_w: int = 9
var grid_h: int = 8
var walls: Dictionary = {}
var goals: Dictionary = {}
var boxes: Dictionary = {}
var player_cell: Vector2i = Vector2i(4, 4)
var facing: Vector2i = Vector2i(0, 1)
var won: bool = false

var _idle_clock: float = 0.0
var _idle_frame: int = 0

var _anim_active: bool = false
var _anim_is_bump: bool = false
var _anim_elapsed: float = 0.0
var _anim_duration: float = 0.16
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

func _ready() -> void:
	texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST

func sync_board(w: int, h: int, w_dict: Dictionary, g_dict: Dictionary, b_dict: Dictionary, p_cell: Vector2i, is_won: bool) -> void:
	grid_w = maxi(w, 1)
	grid_h = maxi(h, 1)
	walls = w_dict.duplicate()
	goals = g_dict.duplicate()
	boxes = b_dict.duplicate()
	player_cell = p_cell
	won = is_won
	queue_redraw()

func cancel_active_anim() -> void:
	_anim_active = false
	_has_moving_box = false
	_box_hidden_cell = Vector2i(-99, -99)
	_on_done = Callable()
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
	_anim_duration = 0.085 if pushed else 0.075
	_player_from = Vector2(p_from)
	_player_to = Vector2(p_to)
	_has_moving_box = pushed
	if pushed:
		_box_hidden_cell = b_to
		_box_from = Vector2(b_from)
		_box_to = Vector2(b_to)
		_push_ring_cell = b_to
		_push_ring_timer = 0.32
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
	_anim_duration = 0.09
	_player_from = Vector2(p_cell)
	_bump_dir = Vector2(dir_vec)
	_has_moving_box = has_front_box
	if has_front_box:
		_box_hidden_cell = front_box_cell
		_box_from = Vector2(front_box_cell)
	else:
		_box_hidden_cell = Vector2i(-99, -99)
	_blocked_flash_cell = blocked_cell
	_blocked_flash_timer = 0.42
	_on_done = done_cb
	queue_redraw()

func _process(delta: float) -> void:
	var dirty := false
	_idle_clock += delta
	var next_idle := int(_idle_clock / 0.48) % 2
	if next_idle != _idle_frame:
		_idle_frame = next_idle
		dirty = true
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
	draw_rect(Rect2(Vector2.ZERO, area), Color("#111522"), true)
	draw_rect(Rect2(Vector2.ZERO, area), Color("#2B3652"), false, 2.0)

	var pad: float = 20.0
	var raw_tile: float = minf((area.x - pad * 2.0) / float(grid_w), (area.y - pad * 2.0) / float(grid_h))
	var tile: float = maxf(floorf(raw_tile / 4.0) * 4.0, 32.0)
	var px_unit: float = maxf(floorf(tile / 16.0), 2.0)
	var board_px: Vector2 = Vector2(tile * float(grid_w), tile * float(grid_h))
	var origin: Vector2 = ((area - board_px) * 0.5).floor()

	# Pixel dungeon outer drop-frame
	draw_rect(Rect2(origin - Vector2(4, 4), board_px + Vector2(8, 8)), Color("#0A0D16"), true)

	var tex_wall := MotPixelArt.get_tex("wall")
	var tex_floor_a := MotPixelArt.get_tex("floor_a")
	var tex_floor_b := MotPixelArt.get_tex("floor_b")
	var tex_goal := MotPixelArt.get_tex("goal")
	var tex_crate := MotPixelArt.get_tex("crate")
	var tex_crate_goal := MotPixelArt.get_tex("crate_goal")

	# 1. Dungeon Floor, Brick Walls & Rune Targets
	for y in range(grid_h):
		for x in range(grid_w):
			var c := Vector2i(x, y)
			var rect := Rect2(origin + Vector2(float(x), float(y)) * tile, Vector2(tile, tile))
			if walls.has(c):
				draw_texture_rect(tex_wall, rect, false)
			else:
				var ftex := tex_floor_a if ((x + y) % 2 == 0) else tex_floor_b
				draw_texture_rect(ftex, rect, false)
				if goals.has(c):
					var pulse := 1.0 if _idle_frame == 0 else 0.86
					draw_texture_rect(tex_goal, rect, false, Color(1, 1, 1, pulse))

	# 2. Pixel Collision Flash
	if _blocked_flash_timer > 0.0 and _blocked_flash_cell.x >= 0:
		var alpha: float = clampf(_blocked_flash_timer / 0.42, 0.0, 1.0) * 0.65
		var brect := Rect2(origin + Vector2(_blocked_flash_cell) * tile, Vector2(tile, tile))
		draw_rect(brect, Color(0.96, 0.25, 0.37, alpha), true)
		draw_rect(brect.grow(-px_unit), Color(1.0, 0.72, 0.76, minf(alpha + 0.2, 1.0)), false, px_unit)

	# 3. Static Pixel Crates
	for b_key in boxes.keys():
		var b_cell: Vector2i = b_key
		if _anim_active and _has_moving_box and b_cell == _box_hidden_cell:
			continue
		var brect := Rect2(origin + Vector2(b_cell) * tile, Vector2(tile, tile))
		draw_texture_rect(tex_crate_goal if goals.has(b_cell) else tex_crate, brect, false)

	# 4. Moving Crate & Pixel Hero
	var p_draw_grid := Vector2(player_cell)
	if _anim_active:
		var t: float = clampf(_anim_elapsed / maxf(_anim_duration, 0.001), 0.0, 1.0)
		if _anim_is_bump:
			var lunge: float = sin(t * PI) * 0.26
			p_draw_grid = _player_from + _bump_dir * lunge
			if _has_moving_box:
				var b_grid: Vector2 = _box_from + _bump_dir * (lunge * 0.75)
				var mrect := Rect2(origin + b_grid * tile, Vector2(tile, tile))
				draw_texture_rect(tex_crate_goal if goals.has(_box_hidden_cell) else tex_crate, mrect, false)
		else:
			var smooth: float = t * t * (3.0 - 2.0 * t)
			var eased: float = 0.58 * t + 0.42 * smooth
			p_draw_grid = _player_from.lerp(_player_to, eased)
			if _has_moving_box:
				var b_grid: Vector2 = _box_from.lerp(_box_to, eased)
				var mrect := Rect2(origin + b_grid * tile, Vector2(tile, tile))
				draw_texture_rect(tex_crate_goal if goals.has(_box_hidden_cell) else tex_crate, mrect, false)

	# Pixel square burst on goal placement
	if _push_ring_timer > 0.0 and _push_ring_cell.x >= 0 and goals.has(_push_ring_cell):
		var rt: float = 1.0 - (_push_ring_timer / 0.32)
		var grect := Rect2(origin + Vector2(_push_ring_cell) * tile, Vector2(tile, tile)).grow(rt * px_unit * 3.0)
		draw_rect(grect, Color(0.43, 0.91, 0.72, (1.0 - rt) * 0.85), false, px_unit)

	var bob_y: float = (-px_unit if (_idle_frame == 1 and not _anim_active) else 0.0)
	var prect := Rect2((origin + p_draw_grid * tile).floor() + Vector2(0, bob_y), Vector2(tile, tile))
	# Pixel foot shadow
	var shadow_r := Rect2(
		origin + p_draw_grid * tile + Vector2(tile * 0.25, tile * 0.82),
		Vector2(tile * 0.50, px_unit * 1.5)
	)
	draw_rect(shadow_r, Color(0.03, 0.04, 0.08, 0.55), true)
	draw_texture_rect(_hero_tex_for_facing(), prect, false)

	if won:
		var banner := Rect2(Vector2(origin.x, origin.y + board_px.y * 0.40), Vector2(board_px.x, 66.0))
		draw_rect(banner, Color(0.07, 0.32, 0.21, 0.96), true)
		draw_rect(banner, Color("#4ADE80"), false, 3.0)
		var font := MotTestbedTheme.semibold_font()
		if font != null:
			draw_string(
				font,
				banner.position + Vector2(20.0, 43.0),
				"★ STAGE CLEAR · 本关完成 ★",
				HORIZONTAL_ALIGNMENT_CENTER,
				banner.size.x - 40.0,
				24,
				Color("#FDE047")
			)

func _hero_tex_for_facing() -> Texture2D:
	if facing == Vector2i(0, -1):
		return MotPixelArt.get_tex("hero_up")
	if facing == Vector2i(-1, 0):
		return MotPixelArt.get_tex("hero_left")
	if facing == Vector2i(1, 0):
		return MotPixelArt.get_tex("hero_right")
	return MotPixelArt.get_tex("hero_down")
