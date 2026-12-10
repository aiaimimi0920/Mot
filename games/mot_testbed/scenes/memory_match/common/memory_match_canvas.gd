extends Control
## Crisp 16-Bit Pixel-Art 4x4 (16-Card) Renderer for Memory Match (`TEXTURE_FILTER_NEAREST`).
## NOTE (Epistemic Safety): Even the renderer only receives symbols for cards whose visual state
## is currently `"revealed"` or `"matched"`; `"hidden"` cards pass `""` so face-down cards are truly opaque!

signal card_clicked(card_number: int)

const GRID_COLS := 4
const GRID_ROWS := 4
const TOTAL_CARDS := 16

var visual_states: Array[String] = []   # 16 items: "hidden" | "revealed" | "matched"
var visible_symbols: Array[String] = [] # 16 items: "" when hidden, else symbol id ("flame", etc.)
var visible_names: Array[String] = []   # 16 items: "" when hidden, else Chinese label ("火焰", etc.)
var hover_idx: int = -1
var won: bool = false

# Animations
var _flip_idx: int = -1
var _flip_timer: float = 0.0
var _flip_duration: float = 0.16

var _mismatch_pair: Vector2i = Vector2i(-1, -1)
var _mismatch_timer: float = 0.0
var _mismatch_duration: float = 0.42

var _match_pair: Vector2i = Vector2i(-1, -1)
var _match_burst_timer: float = 0.0

var _on_anim_done: Callable = Callable()
var _card_rects: Array[Rect2] = []

func _ready() -> void:
	texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST
	mouse_filter = Control.MOUSE_FILTER_STOP
	visual_states.resize(TOTAL_CARDS)
	visible_symbols.resize(TOTAL_CARDS)
	visible_names.resize(TOTAL_CARDS)
	_card_rects.resize(TOTAL_CARDS)
	for i in range(TOTAL_CARDS):
		visual_states[i] = "hidden"
		visible_symbols[i] = ""
		visible_names[i] = ""
		_card_rects[i] = Rect2()

func sync_cards(states: Array[String], syms: Array[String], names_zh: Array[String], is_won: bool) -> void:
	for i in range(TOTAL_CARDS):
		visual_states[i] = states[i] if i < states.size() else "hidden"
		visible_symbols[i] = syms[i] if i < syms.size() else ""
		visible_names[i] = names_zh[i] if i < names_zh.size() else ""
	won = is_won
	queue_redraw()

func cancel_active_anim() -> void:
	_flip_idx = -1
	_flip_timer = 0.0
	_mismatch_pair = Vector2i(-1, -1)
	_mismatch_timer = 0.0
	_on_anim_done = Callable()
	queue_redraw()

func play_reveal_anim(idx: int, is_matched: bool, matched_other_idx: int, done_cb: Callable) -> void:
	_flip_idx = idx
	_flip_duration = 0.15
	_flip_timer = _flip_duration
	if is_matched:
		_match_pair = Vector2i(matched_other_idx, idx)
		_match_burst_timer = 0.38
	_on_anim_done = done_cb
	queue_redraw()

func play_mismatch_hold_and_hide(first_idx: int, second_idx: int, done_cb: Callable) -> void:
	_flip_idx = second_idx
	_flip_duration = 0.14
	_flip_timer = _flip_duration
	_mismatch_pair = Vector2i(first_idx, second_idx)
	_mismatch_duration = 0.44
	_mismatch_timer = _mismatch_duration
	_on_anim_done = done_cb
	queue_redraw()

func _process(delta: float) -> void:
	var dirty := false
	if _match_burst_timer > 0.0:
		_match_burst_timer = maxf(0.0, _match_burst_timer - delta)
		dirty = true

	if _flip_timer > 0.0:
		_flip_timer = maxf(0.0, _flip_timer - delta)
		dirty = true
		if _flip_timer <= 0.0 and _mismatch_timer <= 0.0:
			_flip_idx = -1
			var cb := _on_anim_done
			_on_anim_done = Callable()
			queue_redraw()
			if cb.is_valid():
				cb.call()
			return

	if _mismatch_timer > 0.0:
		_mismatch_timer = maxf(0.0, _mismatch_timer - delta)
		dirty = true
		if _mismatch_timer <= 0.0:
			_flip_idx = -1
			_mismatch_pair = Vector2i(-1, -1)
			var cb2 := _on_anim_done
			_on_anim_done = Callable()
			queue_redraw()
			if cb2.is_valid():
				cb2.call()
			return

	if dirty:
		queue_redraw()

func _gui_input(event: InputEvent) -> void:
	if event is InputEventMouseMotion:
		var new_hover := _hit_test_card(event.position)
		if new_hover != hover_idx:
			hover_idx = new_hover
			queue_redraw()
	elif event is InputEventMouseButton and event.button_index == MOUSE_BUTTON_LEFT and event.pressed:
		var hit := _hit_test_card(event.position)
		if hit >= 0:
			card_clicked.emit(hit + 1)

func _notification(what: int) -> void:
	if what == NOTIFICATION_MOUSE_EXIT and hover_idx != -1:
		hover_idx = -1
		queue_redraw()

func _hit_test_card(pos: Vector2) -> int:
	for i in range(_card_rects.size()):
		if _card_rects[i].has_point(pos):
			return i
	return -1

func _draw() -> void:
	var area: Vector2 = size
	draw_rect(Rect2(Vector2.ZERO, area), Color("#111522"), true)
	draw_rect(Rect2(Vector2.ZERO, area), Color("#2B3652"), false, 2.0)

	var pad: float = 22.0
	var gap: float = 14.0
	var avail_w: float = area.x - pad * 2.0 - gap * float(GRID_COLS - 1)
	var avail_h: float = area.y - pad * 2.0 - gap * float(GRID_ROWS - 1)
	var raw_tile: float = minf(avail_w / float(GRID_COLS), avail_h / float(GRID_ROWS))
	var tile: float = maxf(floorf(raw_tile / 4.0) * 4.0, 48.0)
	var px_unit: float = maxf(floorf(tile / 16.0), 2.0)

	var board_px := Vector2(
		tile * float(GRID_COLS) + gap * float(GRID_COLS - 1),
		tile * float(GRID_ROWS) + gap * float(GRID_ROWS - 1)
	)
	var origin := ((area - board_px) * 0.5).floor()

	# Subtle table mat frame
	draw_rect(Rect2(origin - Vector2(12, 12), board_px + Vector2(24, 24)), Color("#0B0E18"), true)
	draw_rect(Rect2(origin - Vector2(12, 12), board_px + Vector2(24, 24)), Color("#25304A"), false, 2.0)

	var tex_back := MotPixelArt.get_tex("card_back")
	var tex_front := MotPixelArt.get_tex("card_front")
	var tex_matched := MotPixelArt.get_tex("card_matched")
	var font := MotTestbedTheme.semibold_font()

	for i in range(TOTAL_CARDS):
		var col := i % GRID_COLS
		var row := i / GRID_COLS
		var base_pos := origin + Vector2(float(col) * (tile + gap), float(row) * (tile + gap))
		var full_rect := Rect2(base_pos, Vector2(tile, tile))
		_card_rects[i] = full_rect

		var st := visual_states[i]
		var draw_r := full_rect

		# Mismatch shake on the two mismatched cards before they flip back down
		if _mismatch_timer > 0.0 and (i == _mismatch_pair.x or i == _mismatch_pair.y):
			var shake_x := sin(_mismatch_timer * 48.0) * px_unit * 1.4
			draw_r.position.x += shake_x

		# Horizontal pixel flip scale
		if i == _flip_idx and _flip_timer > 0.0:
			var prog := 1.0 - (_flip_timer / maxf(_flip_duration, 0.001))
			var scale_x := clampf(absf(prog * 2.0 - 1.0), 0.15, 1.0)
			var w := floorf(tile * scale_x)
			draw_r.position.x += floorf((tile - w) * 0.5)
			draw_r.size.x = w

		# Card drop shadow
		draw_rect(Rect2(draw_r.position + Vector2(0, px_unit), draw_r.size), Color(0.02, 0.03, 0.06, 0.65), true)

		if st == "hidden":
			draw_texture_rect(tex_back, draw_r, false)
			if i == hover_idx and _mismatch_timer <= 0.0:
				draw_rect(draw_r, Color("#7DD3FC"), false, 2.0)
			# Crisp card number badge (1..16) in top-left corner
			if font != null and draw_r.size.x > tile * 0.45:
				var badge_r := Rect2(draw_r.position + Vector2(px_unit * 1.4, px_unit * 1.4), Vector2(px_unit * 4.4, px_unit * 3.2))
				draw_rect(badge_r, Color(0.06, 0.08, 0.14, 0.85), true)
				draw_string(
					font,
					badge_r.position + Vector2(0, badge_r.size.y - 4.0),
					str(i + 1),
					HORIZONTAL_ALIGNMENT_CENTER,
					badge_r.size.x,
					15,
					Color("#CBD5E1")
				)
		else:
			var bg_tex := tex_matched if st == "matched" else tex_front
			draw_texture_rect(bg_tex, draw_r, false)
			var sym := visible_symbols[i]
			if sym != "":
				var sym_tex := MotPixelArt.get_tex("sym_" + sym)
				if sym_tex != null:
					var icon_pad := floorf(tile * 0.14)
					var icon_r := Rect2(
						draw_r.position + Vector2(icon_pad * (draw_r.size.x / tile), icon_pad * 0.85),
						Vector2(maxf(draw_r.size.x - icon_pad * 2.0 * (draw_r.size.x / tile), 8.0), tile - icon_pad * 2.1)
					)
					draw_texture_rect(sym_tex, icon_r, false)

			if font != null and draw_r.size.x > tile * 0.55:
				draw_string(
					font,
					draw_r.position + Vector2(px_unit * 1.5, px_unit * 3.6),
					str(i + 1),
					HORIZONTAL_ALIGNMENT_LEFT,
					tile * 0.4,
					14,
					Color("#A7F3D0") if st == "matched" else Color("#94A3B8")
				)
				var zh := visible_names[i]
				if zh != "":
					draw_string(
						font,
						draw_r.position + Vector2(0, tile - px_unit * 1.4),
						zh,
						HORIZONTAL_ALIGNMENT_CENTER,
						draw_r.size.x,
						15,
						Color("#A7F3D0") if st == "matched" else Color("#F8FAFC")
					)

		# Mismatch crimson border alert
		if _mismatch_timer > 0.0 and (i == _mismatch_pair.x or i == _mismatch_pair.y):
			draw_rect(draw_r, Color("#FB7185"), false, 3.0)

		# Match emerald burst ring
		if _match_burst_timer > 0.0 and (i == _match_pair.x or i == _match_pair.y):
			var rt := 1.0 - (_match_burst_timer / 0.38)
			draw_rect(draw_r.grow(rt * px_unit * 2.5), Color(0.30, 0.92, 0.62, (1.0 - rt) * 0.90), false, 3.0)

	if won:
		var banner := Rect2(Vector2(origin.x, origin.y + board_px.y * 0.40), Vector2(board_px.x, 68.0))
		draw_rect(banner, Color(0.07, 0.32, 0.21, 0.96), true)
		draw_rect(banner, Color("#4ADE80"), false, 3.0)
		if font != null:
			draw_string(
				font,
				banner.position + Vector2(20.0, 44.0),
				"★ ALL 8 PAIRS MATCHED · 记忆全清 ★",
				HORIZONTAL_ALIGNMENT_CENTER,
				banner.size.x - 40.0,
				24,
				Color("#FDE047")
			)
