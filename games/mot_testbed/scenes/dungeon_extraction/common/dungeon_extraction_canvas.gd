extends Control
## Crisp 16-Bit Pixel-Art 7x5 Dungeon Extraction Renderer (`TEXTURE_FILTER_NEAREST`).
## Draws walls, floor slabs (cost 1), toxic swamps (cost 3), escape ladder, keys, iron gates,
## stamina torches, value-badged treasures, directional pixel hero, and action buttons!

signal tile_clicked(row: int, col: int)
signal pickup_clicked()
signal extract_clicked()

const ROWS := 5
const COLS := 7

var map_rows: Array[String] = []
var loot_items: Array = [] # [{id, name, row, col, gold, sprite}]
var hero_rc: Vector2i = Vector2i(3, 1)
var hero_dir: String = "right"
var exit_rc: Vector2i = Vector2i(3, 1)
var stamina: int = 11
var max_stamina_display: int = 11
var backpack: Array = []
var backpack_cap: int = 2
var has_key: bool = false
var carried_gold: int = 0
var extracted_gold: int = 0
var game_status: String = "exploring" # "exploring" | "extracted" | "collapsed"
var can_pickup_here: bool = false
var can_extract_here: bool = false

var hover_btn: String = ""
var _pickup_rect: Rect2 = Rect2()
var _extract_rect: Rect2 = Rect2()
var _anim_timer: float = 0.0
var _on_anim_done: Callable = Callable()

func _ready() -> void:
	texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST
	mouse_filter = Control.MOUSE_FILTER_STOP

func sync_dungeon(
	m_rows: Array[String],
	loots: Array,
	h_rc: Vector2i,
	h_dir: String,
	e_rc: Vector2i,
	cur_stam: int,
	max_stam: int,
	bp: Array,
	bp_cap: int,
	key_held: bool,
	c_gold: int,
	ex_gold: int,
	status: String,
	allow_pickup: bool,
	allow_extract: bool
) -> void:
	map_rows = m_rows.duplicate()
	loot_items = loots.duplicate(true)
	hero_rc = h_rc
	hero_dir = h_dir
	exit_rc = e_rc
	stamina = cur_stam
	max_stamina_display = maxi(max_stam, cur_stam)
	backpack = bp.duplicate(true)
	backpack_cap = bp_cap
	has_key = key_held
	carried_gold = c_gold
	extracted_gold = ex_gold
	game_status = status
	can_pickup_here = allow_pickup
	can_extract_here = allow_extract
	queue_redraw()

func cancel_active_anim() -> void:
	_anim_timer = 0.0
	_on_anim_done = Callable()
	queue_redraw()

func play_step_anim(dur: float, done_cb: Callable) -> void:
	_anim_timer = maxf(0.05, dur)
	_on_anim_done = done_cb
	queue_redraw()

func _process(delta: float) -> void:
	if _anim_timer > 0.0:
		_anim_timer = maxf(0.0, _anim_timer - delta)
		queue_redraw()
		if _anim_timer <= 0.0:
			var cb := _on_anim_done
			_on_anim_done = Callable()
			if cb.is_valid():
				cb.call()

func _gui_input(event: InputEvent) -> void:
	if event is InputEventMouseMotion:
		var nb := ""
		if can_pickup_here and _pickup_rect.has_point(event.position):
			nb = "pickup"
		elif can_extract_here and _extract_rect.has_point(event.position):
			nb = "extract"
		if nb != hover_btn:
			hover_btn = nb
			queue_redraw()
	elif event is InputEventMouseButton and event.button_index == MOUSE_BUTTON_LEFT and event.pressed:
		if game_status != "exploring":
			return
		if can_pickup_here and _pickup_rect.has_point(event.position):
			pickup_clicked.emit()
			return
		if can_extract_here and _extract_rect.has_point(event.position):
			extract_clicked.emit()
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

	var title := "地牢负重撤离 7×5  ·  石板耗 1 体力 / 毒沼耗 3 体力（耗尽未撤离则收益清零！）"
	var tcol := Color("#E2E8F0")
	if game_status == "extracted":
		title = "★ 安全登梯撤离！成功带出 %d 金宝物 ★" % extracted_gold
		tcol = Color("#4ADE80")
	elif game_status == "collapsed":
		title = "💀 体力耗尽倒在地牢！未能撤离，携带宝物全部清零（点『重置』再战）"
		tcol = Color("#FB7185")

	draw_string(font_bold, Vector2(inner.position.x + 20.0, inner.position.y + 33.0), title, HORIZONTAL_ALIGNMENT_LEFT, -1, 17, tcol)

	# Top-right Stamina & Backpack Pills
	var stam_rect := Rect2(Vector2(inner.end.x - 376.0, inner.position.y + 11.0), Vector2(174.0, 32.0))
	var stam_low := (stamina <= 3 and game_status == "exploring")
	draw_rect(stam_rect, Color("#33151E") if stam_low else Color("#18263A"), true)
	draw_rect(stam_rect, Color("#FB7185") if stam_low else Color("#38BDF8"), false, 2.0)
	draw_string(
		font_bold,
		Vector2(stam_rect.position.x, stam_rect.position.y + 22.0),
		"🔥 剩余体力: %d" % stamina,
		HORIZONTAL_ALIGNMENT_CENTER,
		stam_rect.size.x,
		15,
		Color("#FECDD3") if stam_low else Color("#BAE6FD")
	)

	var bp_rect := Rect2(Vector2(inner.end.x - 192.0, inner.position.y + 11.0), Vector2(174.0, 32.0))
	draw_rect(bp_rect, Color("#251F12"), true)
	draw_rect(bp_rect, Color("#FACC15"), false, 2.0)
	draw_string(
		font_bold,
		Vector2(bp_rect.position.x, bp_rect.position.y + 22.0),
		"🎒 背包 %d/%d (%d金)%s" % [backpack.size(), backpack_cap, carried_gold, " 🔑" if has_key else ""],
		HORIZONTAL_ALIGNMENT_CENTER,
		bp_rect.size.x,
		14,
		Color("#FEF08A")
	)

	# Compute 7x5 Grid Layout
	var avail_w := inner.size.x - 96.0
	var avail_h := inner.size.y - 146.0
	var cell_sz := floorf(clampf(minf(avail_w / float(COLS), avail_h / float(ROWS)), 54.0, 96.0))
	var board_w := cell_sz * float(COLS)
	var board_h := cell_sz * float(ROWS)
	var sx := floorf(inner.position.x + (inner.size.x - board_w) * 0.5 + 10.0)
	var sy := floorf(inner.position.y + 64.0 + (avail_h - board_h) * 0.5)

	draw_rect(Rect2(Vector2(sx - 6, sy - 6), Vector2(board_w + 12, board_h + 12)), Color("#131A2A"), true)
	draw_rect(Rect2(Vector2(sx - 6, sy - 6), Vector2(board_w + 12, board_h + 12)), Color("#33415E"), false, 2.0)

	for c in range(COLS):
		draw_string(font_bold, Vector2(sx + float(c) * cell_sz, sy - 12.0), "%d列" % (c + 1), HORIZONTAL_ALIGNMENT_CENTER, cell_sz, 13, Color("#64748B"))
	for r in range(ROWS):
		draw_string(font_bold, Vector2(sx - 48.0, sy + float(r) * cell_sz + cell_sz * 0.5 + 5.0), "%d行" % (r + 1), HORIZONTAL_ALIGNMENT_RIGHT, 38.0, 13, Color("#64748B"))

	var tex_wall := MotPixelArt.get_tex("wall")
	var tex_fa := MotPixelArt.get_tex("floor_a")
	var tex_fb := MotPixelArt.get_tex("floor_b")
	var tex_swamp := MotPixelArt.get_tex("swamp_tile")
	var tex_ladder := MotPixelArt.get_tex("exit_ladder")
	var tex_key := MotPixelArt.get_tex("iron_key")
	var tex_gate := MotPixelArt.get_tex("iron_gate_closed")
	var tex_torch := MotPixelArt.get_tex("sym_flame")

	for r in range(ROWS):
		var row_str := map_rows[r] if r < map_rows.size() else "......."
		for c in range(COLS):
			var ch := row_str.substr(c, 1) if c < row_str.length() else "."
			var trect := Rect2(Vector2(sx + float(c) * cell_sz, sy + float(r) * cell_sz), Vector2(cell_sz, cell_sz))
			var floor_tex := tex_fa if ((r + c) % 2 == 0) else tex_fb
			if floor_tex != null:
				draw_texture_rect(floor_tex, trect, false)

			if ch == "#":
				if tex_wall != null:
					draw_texture_rect(tex_wall, trect, false)
			elif ch == "~":
				if tex_swamp != null:
					draw_texture_rect(tex_swamp, trect, false)
				draw_string(font_bold, Vector2(trect.position.x + 4, trect.end.y - 6), "毒沼-3", HORIZONTAL_ALIGNMENT_LEFT, -1, 11, Color("#E9D5FF"))
			elif ch == "E":
				draw_rect(trect, Color(0.20, 0.83, 0.60, 0.16), true)
				draw_rect(trect, Color("#34D399"), false, 2.0)
				if tex_ladder != null:
					var lsz := floorf(cell_sz * 0.68)
					draw_texture_rect(tex_ladder, Rect2(trect.position + Vector2((cell_sz - lsz) * 0.5, (cell_sz - lsz) * 0.5 - 4.0), Vector2(lsz, lsz)), false)
				draw_string(font_bold, Vector2(trect.position.x, trect.end.y - 5), "撤离梯", HORIZONTAL_ALIGNMENT_CENTER, cell_sz, 12, Color("#6EE7B7"))
			elif ch == "K":
				if tex_key != null:
					var ksz := floorf(cell_sz * 0.58)
					draw_texture_rect(tex_key, Rect2(trect.position + Vector2((cell_sz - ksz) * 0.5, (cell_sz - ksz) * 0.5 - 4.0), Vector2(ksz, ksz)), false)
				draw_string(font_bold, Vector2(trect.position.x, trect.end.y - 5), "钥匙", HORIZONTAL_ALIGNMENT_CENTER, cell_sz, 12, Color("#FDE047"))
			elif ch == "D":
				if tex_gate != null:
					draw_texture_rect(tex_gate, trect, false)
				draw_string(font_bold, Vector2(trect.position.x, trect.end.y - 5), "铁门", HORIZONTAL_ALIGNMENT_CENTER, cell_sz, 12, Color("#FDE047"))
			elif ch == "T":
				draw_rect(trect, Color(0.98, 0.57, 0.24, 0.14), true)
				if tex_torch != null:
					var fsz := floorf(cell_sz * 0.58)
					draw_texture_rect(tex_torch, Rect2(trect.position + Vector2((cell_sz - fsz) * 0.5, (cell_sz - fsz) * 0.5 - 4.0), Vector2(fsz, fsz)), false)
				draw_string(font_bold, Vector2(trect.position.x, trect.end.y - 5), "火把+体力", HORIZONTAL_ALIGNMENT_CENTER, cell_sz, 11, Color("#FDBA74"))

	# Draw Loot Items on Floor
	for item in loot_items:
		var lr := int(item.get("row", 1)) - 1
		var lc := int(item.get("col", 1)) - 1
		var lrect := Rect2(Vector2(sx + float(lc) * cell_sz, sy + float(lr) * cell_sz), Vector2(cell_sz, cell_sz))
		var ltex := MotPixelArt.get_tex(str(item.get("sprite", "loot_coin_10")))
		if ltex != null:
			var isz := floorf(cell_sz * 0.54)
			draw_texture_rect(ltex, Rect2(lrect.position + Vector2((cell_sz - isz) * 0.5, 6.0), Vector2(isz, isz)), false)
		var gval := int(item.get("gold", 10))
		var badge_col := Color("#FDE047") if gval >= 90 else (Color("#7DD3FC") if gval >= 40 else Color("#CBD5E1"))
		draw_string(font_bold, Vector2(lrect.position.x, lrect.end.y - 6.0), "%d金" % gval, HORIZONTAL_ALIGNMENT_CENTER, cell_sz, 13, badge_col)

	# Draw Hero
	var h_key := "hero_" + (hero_dir if hero_dir in ["up", "down", "left", "right"] else "down")
	var h_tex := MotPixelArt.get_tex(h_key)
	var hrect := Rect2(
		Vector2(sx + float(hero_rc.y - 1) * cell_sz, sy + float(hero_rc.x - 1) * cell_sz),
		Vector2(cell_sz, cell_sz)
	)
	if h_tex != null:
		var hsz := floorf(cell_sz * 0.72)
		draw_texture_rect(h_tex, Rect2(hrect.position + Vector2((cell_sz - hsz) * 0.5, (cell_sz - hsz) * 0.5 - 2.0), Vector2(hsz, hsz)), false)

	# Bottom Human Action Buttons
	_pickup_rect = Rect2()
	_extract_rect = Rect2()
	var by := inner.end.y - 52.0
	if game_status == "exploring":
		var bw := 200.0
		var gap := 16.0
		var bx := floorf(inner.position.x + (inner.size.x - (bw * 2.0 + gap)) * 0.5)
		_pickup_rect = Rect2(Vector2(bx, by), Vector2(bw, 38.0))
		_extract_rect = Rect2(Vector2(bx + bw + gap, by), Vector2(bw, 38.0))

		var p_bg := (Color("#1D4ED8") if hover_btn != "pickup" else Color("#2563EB")) if can_pickup_here else Color("#161E2E")
		draw_rect(_pickup_rect, p_bg, true)
		draw_rect(_pickup_rect, Color("#60A5FA") if can_pickup_here else Color("#334155"), false, 2.0)
		draw_string(font_bold, Vector2(_pickup_rect.position.x, _pickup_rect.position.y + 25.0), "🎒 拾取宝物 (Space/E)", HORIZONTAL_ALIGNMENT_CENTER, bw, 14, Color("#F8FAFC") if can_pickup_here else Color("#475569"))

		var e_bg := (Color("#15803D") if hover_btn != "extract" else Color("#16A34A")) if can_extract_here else Color("#161E2E")
		draw_rect(_extract_rect, e_bg, true)
		draw_rect(_extract_rect, Color("#4ADE80") if can_extract_here else Color("#334155"), false, 2.0)
		draw_string(font_bold, Vector2(_extract_rect.position.x, _extract_rect.position.y + 25.0), "🪜 登梯安全撤离 (Enter)", HORIZONTAL_ALIGNMENT_CENTER, bw, 14, Color("#DCFCE7") if can_extract_here else Color("#475569"))
	else:
		draw_string(font_reg, Vector2(inner.position.x, by + 24.0), "本局已结束，点击顶部『重置』可重新挑战地牢路线", HORIZONTAL_ALIGNMENT_CENTER, inner.size.x, 14, Color("#94A3B8"))
