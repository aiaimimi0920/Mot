extends Control
## Crisp 16-Bit Pixel-Art Rune Cipher (3-Slot Mastermind) Renderer (`TEXTURE_FILTER_NEAREST`).
## Epistemic Redline: NEVER receives `_secret_code`! Renders only public `palette_size`,
## public `history` rows (`guess` + `exact_hits` + `partial_hits`), and human interactive draft slots.

signal palette_rune_clicked(rune_id: int)
signal draft_backspace_clicked()
signal draft_submit_clicked()

const RUNE_META := {
	1: {"name": "火焰", "tex": "sym_flame", "color": Color("#FB923C")},
	2: {"name": "星辰", "tex": "sym_star", "color": Color("#FACC15")},
	3: {"name": "宝石", "tex": "sym_gem", "color": Color("#38BDF8")},
	4: {"name": "月亮", "tex": "sym_moon", "color": Color("#C084FC")},
	5: {"name": "树叶", "tex": "sym_leaf", "color": Color("#4ADE80")},
	6: {"name": "闪电", "tex": "sym_bolt", "color": Color("#FDE047")},
}

var palette_size: int = 6
var max_attempts: int = 6
var history_rows: Array = [] # [{attempt, guess:[a,b,c], exact_hits, partial_hits}]
var draft_slots: Array[int] = []
var game_status: String = "playing" # "playing" | "won" | "lost"

var hover_palette_id: int = -1
var hover_back_btn: bool = false
var hover_submit_btn: bool = false

var _anim_row_idx: int = -1
var _anim_timer: float = 0.0
var _anim_duration: float = 0.20
var _on_anim_done: Callable = Callable()

var _palette_rects: Dictionary = {}
var _back_rect: Rect2 = Rect2()
var _submit_rect: Rect2 = Rect2()

func _ready() -> void:
	texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST
	mouse_filter = Control.MOUSE_FILTER_STOP

func sync_cipher(
	p_size: int,
	max_att: int,
	hist: Array,
	draft: Array[int],
	status: String
) -> void:
	palette_size = clampi(p_size, 3, 6)
	max_attempts = maxi(max_att, 1)
	history_rows = hist.duplicate(true)
	draft_slots = draft.duplicate()
	game_status = status
	queue_redraw()

func cancel_active_anim() -> void:
	_anim_row_idx = -1
	_anim_timer = 0.0
	_on_anim_done = Callable()
	queue_redraw()

func play_submit_anim(row_idx: int, done_cb: Callable) -> void:
	_anim_row_idx = row_idx
	_anim_duration = 0.22
	_anim_timer = _anim_duration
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
		var np := -1
		for rid in _palette_rects.keys():
			if (_palette_rects[rid] as Rect2).has_point(event.position):
				np = int(rid)
				break
		var nb := _back_rect.has_point(event.position)
		var ns := _submit_rect.has_point(event.position)
		if np != hover_palette_id or nb != hover_back_btn or ns != hover_submit_btn:
			hover_palette_id = np
			hover_back_btn = nb
			hover_submit_btn = ns
			queue_redraw()
	elif event is InputEventMouseButton and event.button_index == MOUSE_BUTTON_LEFT and event.pressed:
		if game_status != "playing":
			return
		for rid in _palette_rects.keys():
			if (_palette_rects[rid] as Rect2).has_point(event.position):
				palette_rune_clicked.emit(int(rid))
				return
		if _back_rect.has_point(event.position):
			draft_backspace_clicked.emit()
			return
		if _submit_rect.has_point(event.position):
			draft_submit_clicked.emit()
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

	# Header Seal & Title
	var seal_tex := MotPixelArt.get_tex("rune_seal_unlocked" if game_status == "won" else "rune_seal_locked")
	if seal_tex != null:
		draw_texture_rect(seal_tex, Rect2(Vector2(inner.position.x + 20.0, inner.position.y + 12.0), Vector2(30.0, 30.0)), false)

	var title_txt := "符文密码破译（%d 选 3 不重复 · 全对=位置种类皆对 / 半对=种类对位置错）" % palette_size
	var title_col := Color("#E2E8F0")
	if game_status == "won":
		title_txt = "★ 符文圣印已成功破译！秘锁开启 ★"
		title_col = Color("#4ADE80")
	elif game_status == "lost":
		title_txt = "✕ 破译次数已耗尽，圣印重新锁死（点顶部『重置』再战）"
		title_col = Color("#FB7185")

	draw_string(
		font_bold,
		Vector2(inner.position.x + 58.0, inner.position.y + 34.0),
		title_txt,
		HORIZONTAL_ALIGNMENT_LEFT,
		-1,
		17,
		title_col
	)

	var rem := maxi(0, max_attempts - history_rows.size())
	var pill_rect := Rect2(Vector2(inner.end.x - 186.0, inner.position.y + 12.0), Vector2(166.0, 32.0))
	draw_rect(pill_rect, Color("#1F1930"), true)
	draw_rect(pill_rect, Color("#A855F7"), false, 2.0)
	draw_string(
		font_bold,
		Vector2(pill_rect.position.x, pill_rect.position.y + 22.0),
		"剩余机会: %d / %d" % [rem, max_attempts],
		HORIZONTAL_ALIGNMENT_CENTER,
		pill_rect.size.x,
		15,
		Color("#E9D5FF")
	)

	# Center History Tablet (max_attempts rows)
	var tablet_w := clampf(inner.size.x - 80.0, 440.0, 680.0)
	var tablet_x := floorf(inner.position.x + (inner.size.x - tablet_w) * 0.5)
	var top_y := inner.position.y + 56.0
	var bottom_bar_h := 94.0
	var avail_rows_h := inner.size.y - 68.0 - bottom_bar_h
	var row_gap := 7.0
	var row_h := floorf(clampf((avail_rows_h - row_gap * float(max_attempts - 1)) / float(max_attempts), 40.0, 58.0))

	for r in range(max_attempts):
		var ry := top_y + float(r) * (row_h + row_gap)
		if r == _anim_row_idx and _anim_timer > 0.0:
			var t := _anim_timer / maxf(_anim_duration, 0.01)
			ry -= sin(t * PI) * 4.0
		var rrect := Rect2(Vector2(tablet_x, ry), Vector2(tablet_w, row_h))

		var is_submitted := r < history_rows.size()
		var is_active_draft := (r == history_rows.size() and game_status == "playing")

		var row_bg := Color("#12192A")
		var row_bd := Color("#23304A")
		if is_submitted:
			var hrow: Dictionary = history_rows[r]
			if int(hrow.get("exact_hits", 0)) == 3:
				row_bg = Color("#0D2B22")
				row_bd = Color("#34D399")
			else:
				row_bg = Color("#161F33")
				row_bd = Color("#36486B")
		elif is_active_draft:
			row_bg = Color("#1A233B")
			row_bd = Color("#7DD3FC")

		draw_rect(rrect, row_bg, true)
		draw_rect(rrect, row_bd, false, 2.0 if is_active_draft or is_submitted else 1.0)

		# Attempt index label
		draw_string(
			font_bold,
			Vector2(rrect.position.x + 14.0, rrect.position.y + row_h * 0.5 + 6.0),
			"第 %d 次" % (r + 1),
			HORIZONTAL_ALIGNMENT_LEFT,
			-1,
			15,
			Color("#94A3B8") if not is_active_draft else Color("#7DD3FC")
		)

		# 3 Rune Slots
		var slot_w := 106.0
		var slot_h := row_h - 10.0
		var slots_start_x := rrect.position.x + 88.0
		for s in range(3):
			var srect := Rect2(Vector2(slots_start_x + float(s) * (slot_w + 10.0), rrect.position.y + 5.0), Vector2(slot_w, slot_h))
			draw_rect(srect, Color("#0C111D"), true)
			var rid := 0
			if is_submitted:
				var garr: Array = history_rows[r].get("guess", [])
				if s < garr.size():
					rid = int(garr[s])
			elif is_active_draft and s < draft_slots.size():
				rid = draft_slots[s]

			if rid > 0 and RUNE_META.has(rid):
				var meta: Dictionary = RUNE_META[rid]
				var rcol: Color = meta["color"]
				draw_rect(srect, Color(rcol.r, rcol.g, rcol.b, 0.14), true)
				draw_rect(srect, rcol, false, 1.5)
				var rtex := MotPixelArt.get_tex(str(meta["tex"]))
				var isz := minf(slot_h - 6.0, 28.0)
				if rtex != null:
					draw_texture_rect(
						rtex,
						Rect2(Vector2(srect.position.x + 10.0, srect.position.y + (slot_h - isz) * 0.5), Vector2(isz, isz)),
						false
					)
				draw_string(
					font_bold,
					Vector2(srect.position.x + 42.0, srect.position.y + slot_h * 0.5 + 6.0),
					"%d·%s" % [rid, str(meta["name"])],
					HORIZONTAL_ALIGNMENT_LEFT,
					-1,
					14,
					rcol
				)
			else:
				draw_rect(srect, Color("#243049"), false, 1.0)
				draw_string(
					font_reg,
					Vector2(srect.position.x, srect.position.y + slot_h * 0.5 + 5.0),
					"槽位 %d" % (s + 1),
					HORIZONTAL_ALIGNMENT_CENTER,
					slot_w,
					13,
					Color("#475569")
				)

		# Right-side Aggregate Feedback Panel
		var fb_x := slots_start_x + 3.0 * (slot_w + 10.0) + 12.0
		var fb_w := rrect.end.x - fb_x - 14.0
		if is_submitted:
			var ex := int(history_rows[r].get("exact_hits", 0))
			var pa := int(history_rows[r].get("partial_hits", 0))
			var fb_txt := ("★ 3 全对 · 破译成功！" if ex == 3 else ("全对 %d   ·   半对 %d" % [ex, pa]))
			var fb_col := Color("#4ADE80") if ex == 3 else (Color("#FDE047") if (ex + pa) > 0 else Color("#64748B"))
			draw_string(
				font_bold,
				Vector2(fb_x, rrect.position.y + row_h * 0.5 + 6.0),
				fb_txt,
				HORIZONTAL_ALIGNMENT_CENTER,
				fb_w,
				15,
				fb_col
			)
		elif is_active_draft:
			draw_string(
				font_reg,
				Vector2(fb_x, rrect.position.y + row_h * 0.5 + 5.0),
				"待提交猜测...",
				HORIZONTAL_ALIGNMENT_CENTER,
				fb_w,
				14,
				Color("#7DD3FC")
			)
		else:
			draw_string(
				font_reg,
				Vector2(fb_x, rrect.position.y + row_h * 0.5 + 5.0),
				"— 隐藏线索 —",
				HORIZONTAL_ALIGNMENT_CENTER,
				fb_w,
				13,
				Color("#334155")
			)

	# Bottom Palette & Submit Controls Bar
	_palette_rects.clear()
	var bar_y := inner.end.y - 78.0
	var btn_w := 86.0
	var btn_h := 56.0
	var p_gap := 8.0
	var total_bar_w := float(palette_size) * (btn_w + p_gap) + 74.0 + p_gap + 108.0
	var bar_x := floorf(inner.position.x + (inner.size.x - total_bar_w) * 0.5)

	for rid in range(1, palette_size + 1):
		var meta: Dictionary = RUNE_META[rid]
		var rcol: Color = meta["color"]
		var prect := Rect2(Vector2(bar_x + float(rid - 1) * (btn_w + p_gap), bar_y), Vector2(btn_w, btn_h))
		_palette_rects[rid] = prect
		var already_in_draft := draft_slots.has(rid)
		var pbg := Color("#121826") if already_in_draft else Color("#1B253B")
		if hover_palette_id == rid and not already_in_draft and game_status == "playing":
			pbg = Color("#263554")
		draw_rect(prect, pbg, true)
		draw_rect(prect, Color("#334155") if already_in_draft else rcol, false, 2.0)

		var rtex := MotPixelArt.get_tex(str(meta["tex"]))
		if rtex != null:
			draw_texture_rect(rtex, Rect2(Vector2(prect.position.x + 8.0, prect.position.y + 14.0), Vector2(26.0, 26.0)), false)
		draw_string(
			font_bold,
			Vector2(prect.position.x + 38.0, prect.position.y + 25.0),
			"#%d" % rid,
			HORIZONTAL_ALIGNMENT_LEFT,
			-1,
			13,
			Color("#64748B") if already_in_draft else Color("#E2E8F0")
		)
		draw_string(
			font_bold,
			Vector2(prect.position.x + 38.0, prect.position.y + 44.0),
			str(meta["name"]),
			HORIZONTAL_ALIGNMENT_LEFT,
			-1,
			14,
			Color("#475569") if already_in_draft else rcol
		)

	var ctrl_x := bar_x + float(palette_size) * (btn_w + p_gap)
	_back_rect = Rect2(Vector2(ctrl_x, bar_y), Vector2(74.0, btn_h))
	var bbg := Color("#28334A") if hover_back_btn else Color("#1D2639")
	draw_rect(_back_rect, bbg, true)
	draw_rect(_back_rect, Color("#64748B"), false, 2.0)
	draw_string(
		font_bold,
		Vector2(_back_rect.position.x, _back_rect.position.y + 34.0),
		"⌫ 退格",
		HORIZONTAL_ALIGNMENT_CENTER,
		_back_rect.size.x,
		15,
		Color("#E2E8F0")
	)

	_submit_rect = Rect2(Vector2(ctrl_x + 74.0 + p_gap, bar_y), Vector2(108.0, btn_h))
	var can_sub := (draft_slots.size() == 3 and game_status == "playing")
	var sbg := (Color("#15803D") if hover_submit_btn else Color("#166534")) if can_sub else Color("#172030")
	draw_rect(_submit_rect, sbg, true)
	draw_rect(_submit_rect, Color("#4ADE80") if can_sub else Color("#334155"), false, 2.0)
	draw_string(
		font_bold,
		Vector2(_submit_rect.position.x, _submit_rect.position.y + 34.0),
		"⚡ 提交破译",
		HORIZONTAL_ALIGNMENT_CENTER,
		_submit_rect.size.x,
		15,
		Color("#DCFCE7") if can_sub else Color("#475569")
	)
