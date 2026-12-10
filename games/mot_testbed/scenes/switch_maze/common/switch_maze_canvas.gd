extends Control
## Crisp 16-Bit Pixel-Art 2D Renderer for Switch Maze (`TEXTURE_FILTER_NEAREST`).

var grid_w: int = 9
var grid_h: int = 5
var walls: Dictionary = {}
var levers: Dictionary = {}
var lever_states: Dictionary = {}
var gates: Dictionary = {}
var exit_cell: Vector2i = Vector2i(7, 1)
var player_cell: Vector2i = Vector2i(2, 3)
var facing: Vector2i = Vector2i(1, 0)
var won: bool = false

var _idle_clock: float = 0.0
var _idle_frame: int = 0

var _anim_active: bool = false
var _anim_is_bump: bool = false
var _anim_elapsed: float = 0.0
var _anim_duration: float = 0.15
var _player_from: Vector2 = Vector2.ZERO
var _player_to: Vector2 = Vector2.ZERO
var _bump_dir: Vector2 = Vector2.ZERO
var _blocked_flash_cell: Vector2i = Vector2i(-99, -99)
var _blocked_flash_timer: float = 0.0
var _lever_pulse_cell: Vector2i = Vector2i(-99, -99)
var _lever_pulse_timer: float = 0.0
var _on_done: Callable = Callable()

func _ready() -> void:
	texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST

func sync_maze(
	w: int,
	h: int,
	w_dict: Dictionary,
	lev_dict: Dictionary,
	lev_state_dict: Dictionary,
	gate_dict: Dictionary,
	e_cell: Vector2i,
	p_cell: Vector2i,
	is_won: bool
) -> void:
	grid_w = maxi(w, 1)
	grid_h = maxi(h, 1)
	walls = w_dict.duplicate()
	levers = lev_dict.duplicate()
	lever_states = lev_state_dict.duplicate()
	gates = gate_dict.duplicate()
	exit_cell = e_cell
	player_cell = p_cell
	won = is_won
	queue_redraw()

func cancel_active_anim() -> void:
	_anim_active = false
	_on_done = Callable()
	queue_redraw()

func play_walk_anim(p_from: Vector2i, p_to: Vector2i, dir_vec: Vector2i, done_cb: Callable) -> void:
	facing = dir_vec
	_anim_active = true
	_anim_is_bump = false
	_anim_elapsed = 0.0
	_anim_duration = 0.155
	_player_from = Vector2(p_from)
	_player_to = Vector2(p_to)
	_on_done = done_cb
	queue_redraw()

func play_bump_anim(p_cell: Vector2i, dir_vec: Vector2i, blocked_cell: Vector2i, done_cb: Callable) -> void:
	facing = dir_vec
	_anim_active = true
	_anim_is_bump = true
	_anim_elapsed = 0.0
	_anim_duration = 0.165
	_player_from = Vector2(p_cell)
	_bump_dir = Vector2(dir_vec)
	_blocked_flash_cell = blocked_cell
	_blocked_flash_timer = 0.42
	_on_done = done_cb
	queue_redraw()

func play_lever_pulse(l_cell: Vector2i, done_cb: Callable) -> void:
	_lever_pulse_cell = l_cell
	_lever_pulse_timer = 0.40
	_anim_active = true
	_anim_is_bump = false
	_anim_elapsed = 0.0
	_anim_duration = 0.14
	_player_from = Vector2(player_cell)
	_player_to = Vector2(player_cell)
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
	if _lever_pulse_timer > 0.0:
		_lever_pulse_timer = maxf(0.0, _lever_pulse_timer - delta)
		dirty = true
	if _anim_active:
		_anim_elapsed += delta
		dirty = true
		if _anim_elapsed >= _anim_duration:
			_anim_active = false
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

	draw_rect(Rect2(origin - Vector2(4, 4), board_px + Vector2(8, 8)), Color("#0A0D16"), true)

	var tex_wall := MotPixelArt.get_tex("wall")
	var tex_floor_a := MotPixelArt.get_tex("floor_a")
	var tex_floor_b := MotPixelArt.get_tex("floor_b")
	var tex_exit := MotPixelArt.get_tex("exit")

	for y in range(grid_h):
		for x in range(grid_w):
			var c := Vector2i(x, y)
			var rect := Rect2(origin + Vector2(float(x), float(y)) * tile, Vector2(tile, tile))
			if walls.has(c):
				draw_texture_rect(tex_wall, rect, false)
			else:
				var ftex := tex_floor_a if ((x + y) % 2 == 0) else tex_floor_b
				draw_texture_rect(ftex, rect, false)
				if c == exit_cell:
					var epulse := 1.0 if _idle_frame == 0 else 0.88
					draw_texture_rect(tex_exit, rect, false, Color(1, 1, 1, epulse))
				if gates.has(c):
					var glid: String = str(gates[c])
					var is_open := bool(lever_states.get(glid, false))
					var gkey := "gate_open" if is_open else ("gate_a_closed" if glid == "A" else "gate_b_closed")
					draw_texture_rect(MotPixelArt.get_tex(gkey), rect, false)
				if levers.has(c):
					var llid: String = str(levers[c])
					var pulled := bool(lever_states.get(llid, false))
					var lkey := "lever_on" if pulled else ("lever_a_off" if llid == "A" else "lever_b_off")
					draw_texture_rect(MotPixelArt.get_tex(lkey), rect, false)

	if _blocked_flash_timer > 0.0 and _blocked_flash_cell.x >= 0:
		var alpha: float = clampf(_blocked_flash_timer / 0.42, 0.0, 1.0) * 0.65
		var brect := Rect2(origin + Vector2(_blocked_flash_cell) * tile, Vector2(tile, tile))
		draw_rect(brect, Color(0.96, 0.25, 0.37, alpha), true)
		draw_rect(brect.grow(-px_unit), Color(1.0, 0.72, 0.76, minf(alpha + 0.2, 1.0)), false, px_unit)

	if _lever_pulse_timer > 0.0 and _lever_pulse_cell.x >= 0:
		var rt: float = 1.0 - (_lever_pulse_timer / 0.40)
		var lrect := Rect2(origin + Vector2(_lever_pulse_cell) * tile, Vector2(tile, tile)).grow(rt * px_unit * 3.0)
		draw_rect(lrect, Color(0.98, 0.82, 0.22, (1.0 - rt) * 0.90), false, px_unit)

	var p_draw_grid := Vector2(player_cell)
	if _anim_active:
		var t: float = clampf(_anim_elapsed / maxf(_anim_duration, 0.001), 0.0, 1.0)
		if _anim_is_bump:
			var lunge: float = sin(t * PI) * 0.26
			p_draw_grid = _player_from + _bump_dir * lunge
		else:
			var smooth: float = t * t * (3.0 - 2.0 * t)
			var eased: float = 0.58 * t + 0.42 * smooth
			p_draw_grid = _player_from.lerp(_player_to, eased)

	var bob_y: float = (-px_unit if (_idle_frame == 1 and not _anim_active) else 0.0)
	var prect := Rect2((origin + p_draw_grid * tile).floor() + Vector2(0, bob_y), Vector2(tile, tile))
	var shadow_r := Rect2(
		origin + p_draw_grid * tile + Vector2(tile * 0.25, tile * 0.82),
		Vector2(tile * 0.50, px_unit * 1.5)
	)
	draw_rect(shadow_r, Color(0.03, 0.04, 0.08, 0.55), true)
	draw_texture_rect(_hero_tex_for_facing(), prect, false)

	if won:
		var banner := Rect2(Vector2(origin.x, origin.y + board_px.y * 0.36), Vector2(board_px.x, 66.0))
		draw_rect(banner, Color(0.07, 0.32, 0.21, 0.96), true)
		draw_rect(banner, Color("#4ADE80"), false, 3.0)
		var font := MotTestbedTheme.semibold_font()
		if font != null:
			draw_string(
				font,
				banner.position + Vector2(20.0, 43.0),
				"★ STAGE CLEAR · 抵达终点 ★",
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
