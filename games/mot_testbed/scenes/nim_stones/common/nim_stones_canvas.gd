extends Control
## Crisp 16-Bit Pixel-Art Nim Temple Stones Renderer (`TEXTURE_FILTER_NEAREST`).
## Supports interactive human play: hover/click any stone `(pile_id, stone_index_from_top)` to take `1..k` stones in 1 click!

signal take_stones_requested(pile_id: int, count: int)

var rule_mode: String = "normal" # "normal" | "misere"
var piles: Array = [3, 4, 5]
var game_status: String = "playing" # "playing" | "won" | "lost"
var player_turns: int = 0
var last_player_move: Array = [] # [pile_id, count]
var last_guardian_move: Array = [] # [pile_id, count]

var hover_pile: int = 0
var hover_take_count: int = 0
var _stone_hitboxes: Array = [] # [{rect:Rect2, pile:int, take:int}]
var _quick_take_btns: Array = [] # [{rect:Rect2, pile:int, take:int}]

var _anim_timer: float = 0.0
var _on_anim_done: Callable = Callable()

func _ready() -> void:
	texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST
	mouse_filter = Control.MOUSE_FILTER_STOP

func sync_altar(
	r_mode: String,
	cur_piles: Array,
	g_status: String,
	p_turns: int,
	p_last: Array,
	g_last: Array
) -> void:
	rule_mode = r_mode
	piles = cur_piles.duplicate()
	game_status = g_status
	player_turns = p_turns
	last_player_move = p_last.duplicate()
	last_guardian_move = g_last.duplicate()
	queue_redraw()

func cancel_active_anim() -> void:
	_anim_timer = 0.0
	_on_anim_done = Callable()
	queue_redraw()

func play_take_anim(dur: float, done_cb: Callable) -> void:
	_anim_timer = maxf(0.06, dur)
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
	if game_status != "playing":
		return
	if event is InputEventMouseMotion:
		var hp := 0
		var htk := 0
		for item: Variant in _stone_hitboxes:
			var d: Dictionary = item as Dictionary
			if (d["rect"] as Rect2).has_point(event.position):
				hp = int(d["pile"])
				htk = int(d["take"])
				break
		if hp == 0:
			for b_item: Variant in _quick_take_btns:
				var bd: Dictionary = b_item as Dictionary
				if (bd["rect"] as Rect2).has_point(event.position):
					hp = int(bd["pile"])
					htk = int(bd["take"])
					break
		if hp != hover_pile or htk != hover_take_count:
			hover_pile = hp
			hover_take_count = htk
			queue_redraw()
	elif event is InputEventMouseButton and event.button_index == MOUSE_BUTTON_LEFT and event.pressed:
		for item: Variant in _stone_hitboxes:
			var d: Dictionary = item as Dictionary
			if (d["rect"] as Rect2).has_point(event.position):
				take_stones_requested.emit(int(d["pile"]), int(d["take"]))
				return
		for b_item: Variant in _quick_take_btns:
			var bd: Dictionary = b_item as Dictionary
			if (bd["rect"] as Rect2).has_point(event.position):
				take_stones_requested.emit(int(bd["pile"]), int(bd["take"]))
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

	var is_misere: bool = (rule_mode == "misere")
	var title_rule := "【反尼姆 · 终石禁咒】拿走最后一颗晶石者判负！" if is_misere else "【正尼姆 · 夺终圣坛】拿走最后一颗晶石者获胜！"
	draw_string(
		font_bold,
		Vector2(inner.position.x + 20.0, inner.position.y + 33.0),
		"取石子博弈  ·  " + title_rule,
		HORIZONTAL_ALIGNMENT_LEFT,
		maxf(140.0, inner.size.x - 390.0),
		16,
		Color("#FDA4AF") if is_misere else Color("#E2E8F0")
	)

	var total_left := 0
	for x: Variant in piles:
		total_left += int(x)

	var mode_pill := Rect2(Vector2(inner.end.x - 366.0, inner.position.y + 11.0), Vector2(168.0, 32.0))
	draw_rect(mode_pill, Color("#2B1522") if is_misere else Color("#152538"), true)
	draw_rect(mode_pill, Color("#FB7185") if is_misere else Color("#38BDF8"), false, 2.0)
	draw_string(font_bold, Vector2(mode_pill.position.x, mode_pill.position.y + 22.0), "☠ 末石判负" if is_misere else "♛ 末石获胜", HORIZONTAL_ALIGNMENT_CENTER, mode_pill.size.x, 14, Color("#FECDD3") if is_misere else Color("#BAE6FD"))

	var st_pill := Rect2(Vector2(inner.end.x - 188.0, inner.position.y + 11.0), Vector2(170.0, 32.0))
	var st_bg := Color("#122B22") if game_status == "won" else (Color("#2B1620") if game_status == "lost" else Color("#241F10"))
	var st_bd := Color("#4ADE80") if game_status == "won" else (Color("#FB7185") if game_status == "lost" else Color("#FACC15"))
	var st_tx := "★ 你已获胜!" if game_status == "won" else ("✕ 守卫获胜" if game_status == "lost" else ("💎 余石: %d 颗" % total_left))
	draw_rect(st_pill, st_bg, true)
	draw_rect(st_pill, st_bd, false, 2.0)
	draw_string(font_bold, Vector2(st_pill.position.x, st_pill.position.y + 22.0), st_tx, HORIZONTAL_ALIGNMENT_CENTER, st_pill.size.x, 14, Color("#86EFAC") if game_status == "won" else (Color("#FECDD3") if game_status == "lost" else Color("#FEF08A")))

	var arena := Rect2(Vector2(inner.position.x + 22.0, inner.position.y + 56.0), Vector2(inner.size.x - 44.0, inner.size.y - 96.0))
	draw_rect(arena, Color("#0E1525"), true)
	draw_rect(arena, Color("#293957"), false, 2.0)

	_stone_hitboxes.clear()
	_quick_take_btns.clear()
	var col_w := arena.size.x / 3.0
	var tex_gem := MotPixelArt.get_tex("sym_gem")
	var pile_colors := [Color("#38BDF8"), Color("#4ADE80"), Color("#FACC15")]

	for p: int in [1, 2, 3]:
		var cnt := int(piles[p - 1]) if (p - 1) < piles.size() else 0
		var zone := Rect2(Vector2(arena.position.x + float(p - 1) * col_w + 12.0, arena.position.y + 14.0), Vector2(col_w - 24.0, arena.size.y - 28.0))
		var p_col: Color = pile_colors[p - 1]
		draw_rect(zone, Color("#131D31"), true)
		draw_rect(zone, p_col if hover_pile == p else Color("#283754"), false, 2.2 if hover_pile == p else 1.5)

		draw_string(font_bold, Vector2(zone.position.x, zone.position.y + 28.0), "第 %d 堆  ·  剩余 %d 颗" % [p, cnt], HORIZONTAL_ALIGNMENT_CENTER, zone.size.x, 16, p_col)

		var altar_base_y := zone.end.y - 68.0
		var ped := Rect2(Vector2(zone.position.x + 22.0, altar_base_y), Vector2(zone.size.x - 44.0, 14.0))
		draw_rect(ped, Color("#334155"), true)
		draw_rect(ped, Color("#64748B"), false, 1.5)

		if cnt == 0:
			draw_string(font_reg, Vector2(zone.position.x, altar_base_y - 46.0), "（已取空）", HORIZONTAL_ALIGNMENT_CENTER, zone.size.x, 14, Color("#475569"))
		else:
			var max_stack_h := maxf(80.0, altar_base_y - (zone.position.y + 52.0))
			var stone_h := clampf(floorf(max_stack_h / float(maxi(cnt, 5)) - 4.0), 20.0, 38.0)
			var stone_w := clampf(zone.size.x * 0.56, 86.0, 148.0)

			# Draw bottom-to-top (idx 0 = bottom, idx cnt-1 = top)
			for idx: int in range(cnt):
				var from_top := cnt - idx # clicking this stone takes `from_top` stones!
				var will_take: bool = (hover_pile == p and hover_take_count >= from_top)
				var sy := altar_base_y - float(idx + 1) * (stone_h + 4.0)
				var srect := Rect2(Vector2(floorf(zone.position.x + (zone.size.x - stone_w) * 0.5), floorf(sy)), Vector2(stone_w, stone_h))
				_stone_hitboxes.append({"rect": srect, "pile": p, "take": from_top})

				var s_bg := Color("#3B1C2E") if (will_take and is_misere) else (Color("#1B3854") if will_take else Color("#1A263D"))
				var s_bd := Color("#F8FAFC") if will_take else p_col
				draw_rect(srect, s_bg, true)
				draw_rect(srect, s_bd, false, 2.2 if will_take else 1.5)

				if tex_gem != null and stone_h >= 22.0:
					draw_texture_rect(tex_gem, Rect2(Vector2(srect.position.x + 8.0, srect.position.y + (stone_h - 18.0) * 0.5), Vector2(18.0, 18.0)), false)
				var lbl := ("拿走 %d 颗" % from_top) if will_take else ("晶石 #%d" % (idx + 1))
				draw_string(font_bold if will_take else font_reg, Vector2(srect.position.x + 14.0, srect.position.y + stone_h * 0.5 + 5.0), lbl, HORIZONTAL_ALIGNMENT_CENTER, stone_w - 18.0, 13, Color("#FEF08A") if will_take else Color("#E2E8F0"))

			# Quick action buttons at bottom of pile (-1 and 全拿)
			var b1 := Rect2(Vector2(zone.position.x + 18.0, zone.end.y - 44.0), Vector2((zone.size.x - 46.0) * 0.5, 32.0))
			var b_all := Rect2(Vector2(b1.end.x + 10.0, zone.end.y - 44.0), Vector2((zone.size.x - 46.0) * 0.5, 32.0))
			_quick_take_btns.append({"rect": b1, "pile": p, "take": 1})
			_quick_take_btns.append({"rect": b_all, "pile": p, "take": cnt})

			draw_rect(b1, Color("#1E293B"), true)
			draw_rect(b1, Color("#475569"), false, 1.5)
			draw_string(font_bold, Vector2(b1.position.x, b1.position.y + 21.0), "拿 1 颗", HORIZONTAL_ALIGNMENT_CENTER, b1.size.x, 13, Color("#E2E8F0"))

			draw_rect(b_all, Color("#1E293B"), true)
			draw_rect(b_all, Color("#475569"), false, 1.5)
			draw_string(font_bold, Vector2(b_all.position.x, b_all.position.y + 21.0), "全拿(%d)" % cnt, HORIZONTAL_ALIGNMENT_CENTER, b_all.size.x, 13, Color("#FDE047"))

	var footer := "悬停并点击某堆从上往下第 k 颗晶石，即可一次从该堆取走 k 颗 · 取后神殿守卫立即最优应手"
	if not last_player_move.is_empty():
		var g_str := ("  ⇄  守卫从第%d堆取 %d 颗" % [int(last_guardian_move[0]), int(last_guardian_move[1])]) if not last_guardian_move.is_empty() else ""
		footer = "上轮交锋：你从第%d堆取 %d 颗%s" % [int(last_player_move[0]), int(last_player_move[1]), g_str]
	draw_string(font_reg, Vector2(inner.position.x, inner.end.y - 12.0), footer, HORIZONTAL_ALIGNMENT_CENTER, inner.size.x, 13, Color("#94A3B8"))
