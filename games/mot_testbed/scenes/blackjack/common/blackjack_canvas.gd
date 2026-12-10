extends Control
## Crisp 16-Bit Pixel-Art Blackjack Casino Felt & Card Renderer (`TEXTURE_FILTER_NEAREST`).
## Epistemic Redline: Never receives `_secret_shoe` or unrevealed `dealer_hole_card`!
## When `dealer_cards[i]["hidden"] == true`, renders the opaque crimson pixel card-back sprite (`bj_card_back`).

signal hit_clicked()
signal stand_clicked()
signal double_clicked()
signal next_hand_clicked()

var dealer_cards_view: Array = [] # [{"rank":"6","suit":"♦","hidden":false}, {"hidden":true}]
var player_cards_view: Array = []
var dealer_display_pts: String = "6 + ?"
var player_display_pts: String = "16"
var hand_phase: String = "player_turn" # "player_turn" | "settled"
var outcome_banner: String = ""
var player_chips: int = 100
var active_bet: int = 10
var hand_number: int = 1
var shoe_remaining: int = 48
var shoe_total: int = 52
var can_double: bool = true
var can_next_hand: bool = false

var hover_btn: String = ""
var _anim_timer: float = 0.0
var _anim_duration: float = 0.16
var _on_anim_done: Callable = Callable()

var _hit_rect: Rect2 = Rect2()
var _stand_rect: Rect2 = Rect2()
var _double_rect: Rect2 = Rect2()
var _next_rect: Rect2 = Rect2()

func _ready() -> void:
	texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST
	mouse_filter = Control.MOUSE_FILTER_STOP

func sync_table(
	d_cards: Array,
	p_cards: Array,
	d_pts: String,
	p_pts: String,
	phase: String,
	banner: String,
	chips: int,
	bet: int,
	h_num: int,
	s_rem: int,
	s_tot: int,
	allow_double: bool,
	allow_next: bool
) -> void:
	dealer_cards_view = d_cards.duplicate(true)
	player_cards_view = p_cards.duplicate(true)
	dealer_display_pts = d_pts
	player_display_pts = p_pts
	hand_phase = phase
	outcome_banner = banner
	player_chips = chips
	active_bet = bet
	hand_number = h_num
	shoe_remaining = s_rem
	shoe_total = s_tot
	can_double = allow_double
	can_next_hand = allow_next
	queue_redraw()

func cancel_active_anim() -> void:
	_anim_timer = 0.0
	_on_anim_done = Callable()
	queue_redraw()

func play_table_anim(dur: float, done_cb: Callable) -> void:
	_anim_duration = maxf(0.08, dur)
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
		var nb := ""
		if hand_phase == "player_turn":
			if _hit_rect.has_point(event.position):
				nb = "hit"
			elif _stand_rect.has_point(event.position):
				nb = "stand"
			elif can_double and _double_rect.has_point(event.position):
				nb = "double"
		elif can_next_hand and _next_rect.has_point(event.position):
			nb = "next"
		if nb != hover_btn:
			hover_btn = nb
			queue_redraw()
	elif event is InputEventMouseButton and event.button_index == MOUSE_BUTTON_LEFT and event.pressed:
		if hand_phase == "player_turn":
			if _hit_rect.has_point(event.position):
				hit_clicked.emit()
			elif _stand_rect.has_point(event.position):
				stand_clicked.emit()
			elif can_double and _double_rect.has_point(event.position):
				double_clicked.emit()
		elif can_next_hand and _next_rect.has_point(event.position):
			next_hand_clicked.emit()

func _draw() -> void:
	var vp := size
	if vp.x < 120.0 or vp.y < 120.0:
		return

	var pad := 16.0
	var inner := Rect2(Vector2(pad, pad), vp - Vector2(pad * 2.0, pad * 2.0))
	# Deep emerald-slate casino table felt (high-contrast pixel dark palette, never pure black!)
	draw_rect(inner, Color("#0C1817"), true)
	draw_rect(inner, Color("#22544B"), false, 2.0)

	var font_bold := MotTestbedTheme.semibold_font()
	var font_reg := MotTestbedTheme.regular_font()

	var head_txt := "二十一点 (Blackjack)  ·  庄家 16 点必补 / 17 点必停（庄家暗牌与发牌靴严格隐藏）"
	draw_string(
		font_bold,
		Vector2(inner.position.x + 22.0, inner.position.y + 34.0),
		head_txt,
		HORIZONTAL_ALIGNMENT_LEFT,
		-1,
		17,
		Color("#A7F3D0")
	)

	# Top-right Shoe & Chips Pills
	var shoe_pill := Rect2(Vector2(inner.end.x - 362.0, inner.position.y + 12.0), Vector2(164.0, 32.0))
	draw_rect(shoe_pill, Color("#13232C"), true)
	draw_rect(shoe_pill, Color("#38BDF8"), false, 2.0)
	draw_string(
		font_bold,
		Vector2(shoe_pill.position.x, shoe_pill.position.y + 22.0),
		"牌靴余牌: %d / %d" % [shoe_remaining, shoe_total],
		HORIZONTAL_ALIGNMENT_CENTER,
		shoe_pill.size.x,
		14,
		Color("#BAE6FD")
	)

	var chip_pill := Rect2(Vector2(inner.end.x - 186.0, inner.position.y + 12.0), Vector2(166.0, 32.0))
	draw_rect(chip_pill, Color("#261E10"), true)
	draw_rect(chip_pill, Color("#FACC15"), false, 2.0)
	var chip_tex := MotPixelArt.get_tex("bj_chip")
	if chip_tex != null:
		draw_texture_rect(chip_tex, Rect2(Vector2(chip_pill.position.x + 10.0, chip_pill.position.y + 5.0), Vector2(22.0, 22.0)), false)
	draw_string(
		font_bold,
		Vector2(chip_pill.position.x + 26.0, chip_pill.position.y + 22.0),
		"筹码: %d (注 %d)" % [player_chips, active_bet],
		HORIZONTAL_ALIGNMENT_CENTER,
		chip_pill.size.x - 30.0,
		14,
		Color("#FEF08A")
	)

	# Dealer Zone
	var zone_w := clampf(inner.size.x - 80.0, 460.0, 740.0)
	var zone_x := floorf(inner.position.x + (inner.size.x - zone_w) * 0.5)
	var card_h := clampf((inner.size.y - 250.0) * 0.46, 96.0, 134.0)
	var card_w := floorf(card_h * 0.72)

	var dealer_y := inner.position.y + 62.0
	draw_string(
		font_bold,
		Vector2(zone_x, dealer_y + 18.0),
		"庄家手牌 (Dealer)   ·   点数: %s" % dealer_display_pts,
		HORIZONTAL_ALIGNMENT_LEFT,
		-1,
		16,
		Color("#CBD5E1")
	)
	_draw_hand_row(dealer_cards_view, Vector2(zone_x, dealer_y + 30.0), zone_w, card_w, card_h, font_bold)

	# Center Outcome / Phase Ribbon
	var mid_y := dealer_y + 42.0 + card_h
	var rib_rect := Rect2(Vector2(zone_x, mid_y), Vector2(zone_w, 38.0))
	var rib_bg := Color("#122624")
	var rib_bd := Color("#2DD4BF")
	var rib_col := Color("#99F6E4")
	var rib_txt := "第 %d 局进行中 · 请选择【要牌 / 停牌 / 双倍】或交由伴玩决策" % hand_number
	if hand_phase == "settled" and outcome_banner != "":
		rib_txt = outcome_banner
		if outcome_banner.contains("获胜") or outcome_banner.contains("庄家爆牌") or outcome_banner.contains("天生 21"):
			rib_bg = Color("#0D2E22")
			rib_bd = Color("#4ADE80")
			rib_col = Color("#86EFAC")
		elif outcome_banner.contains("平局"):
			rib_bg = Color("#292514")
			rib_bd = Color("#FACC15")
			rib_col = Color("#FEF08A")
		else:
			rib_bg = Color("#31131E")
			rib_bd = Color("#FB7185")
			rib_col = Color("#FDA4AF")

	draw_rect(rib_rect, rib_bg, true)
	draw_rect(rib_rect, rib_bd, false, 2.0)
	draw_string(
		font_bold,
		Vector2(rib_rect.position.x, rib_rect.position.y + 25.0),
		rib_txt,
		HORIZONTAL_ALIGNMENT_CENTER,
		rib_rect.size.x,
		16,
		rib_col
	)

	# Player Zone
	var player_y := mid_y + 50.0
	draw_string(
		font_bold,
		Vector2(zone_x, player_y + 18.0),
		"你的手牌 (Player)   ·   点数: %s" % player_display_pts,
		HORIZONTAL_ALIGNMENT_LEFT,
		-1,
		16,
		Color("#7DD3FC")
	)
	_draw_hand_row(player_cards_view, Vector2(zone_x, player_y + 30.0), zone_w, card_w, card_h, font_bold)

	# Bottom Action Buttons
	_hit_rect = Rect2()
	_stand_rect = Rect2()
	_double_rect = Rect2()
	_next_rect = Rect2()

	var btn_y := inner.end.y - 58.0
	var btn_h := 42.0
	if hand_phase == "player_turn":
		var bw := 136.0
		var gap := 14.0
		var total_bw := bw * 3.0 + gap * 2.0
		var bx := floorf(inner.position.x + (inner.size.x - total_bw) * 0.5)

		_hit_rect = Rect2(Vector2(bx, btn_y), Vector2(bw, btn_h))
		_draw_btn(_hit_rect, "🃏 要牌 (Hit)", Color("#1D4ED8"), Color("#60A5FA"), hover_btn == "hit", true, font_bold)

		_stand_rect = Rect2(Vector2(bx + bw + gap, btn_y), Vector2(bw, btn_h))
		_draw_btn(_stand_rect, "✋ 停牌 (Stand)", Color("#15803D"), Color("#4ADE80"), hover_btn == "stand", true, font_bold)

		_double_rect = Rect2(Vector2(bx + (bw + gap) * 2.0, btn_y), Vector2(bw, btn_h))
		_draw_btn(_double_rect, "×2 双倍 (Double)", Color("#B45309"), Color("#FBBF24"), hover_btn == "double", can_double, font_bold)
	elif can_next_hand:
		var nw := 240.0
		_next_rect = Rect2(Vector2(floorf(inner.position.x + (inner.size.x - nw) * 0.5), btn_y), Vector2(nw, btn_h))
		_draw_btn(_next_rect, "↻ 发下一局（保留当前牌靴）", Color("#1D4ED8"), Color("#7DD3FC"), hover_btn == "next", true, font_bold)
	else:
		draw_string(
			font_reg,
			Vector2(inner.position.x, btn_y + 26.0),
			"牌靴余牌不足，请点击顶部『重置』开启新牌靴",
			HORIZONTAL_ALIGNMENT_CENTER,
			inner.size.x,
			15,
			Color("#94A3B8")
		)

func _draw_hand_row(cards: Array, origin: Vector2, zone_w: float, cw: float, ch: float, font_bold: Font) -> void:
	if cards.is_empty():
		return
	var gap := 14.0
	var row_w := float(cards.size()) * cw + float(maxi(0, cards.size() - 1)) * gap
	var sx := origin.x + maxf(0.0, (zone_w - row_w) * 0.5)
	var back_tex := MotPixelArt.get_tex("bj_card_back")

	for i in range(cards.size()):
		var cdict: Dictionary = cards[i]
		var crect := Rect2(Vector2(sx + float(i) * (cw + gap), origin.y), Vector2(cw, ch))
		if bool(cdict.get("hidden", false)):
			if back_tex != null:
				draw_texture_rect(back_tex, crect, false)
			else:
				draw_rect(crect, Color("#7F1D1D"), true)
				draw_rect(crect, Color("#F8FAFC"), false, 2.0)
			draw_string(
				font_bold,
				Vector2(crect.position.x, crect.position.y + ch * 0.5 + 8.0),
				"?",
				HORIZONTAL_ALIGNMENT_CENTER,
				cw,
				26,
				Color("#FEF08A")
			)
		else:
			var rank := str(cdict.get("rank", "?"))
			var suit := str(cdict.get("suit", "♠"))
			var is_red := (suit == "♥" or suit == "♦")
			var ink := Color("#E11D48") if is_red else Color("#0F172A")

			# Crisp pixel ivory playing card face
			draw_rect(crect, Color("#F1F5F9"), true)
			draw_rect(crect, Color("#0F172A"), false, 2.0)
			var inner_c := Rect2(crect.position + Vector2(3, 3), crect.size - Vector2(6, 6))
			draw_rect(inner_c, Color("#CBD5E1"), false, 1.0)

			draw_string(
				font_bold,
				Vector2(crect.position.x + 8.0, crect.position.y + 22.0),
				rank,
				HORIZONTAL_ALIGNMENT_LEFT,
				-1,
				18,
				ink
			)
			draw_string(
				font_bold,
				Vector2(crect.position.x + 8.0, crect.position.y + 40.0),
				suit,
				HORIZONTAL_ALIGNMENT_LEFT,
				-1,
				16,
				ink
			)
			draw_string(
				font_bold,
				Vector2(crect.position.x, crect.position.y + ch * 0.5 + 14.0),
				suit,
				HORIZONTAL_ALIGNMENT_CENTER,
				cw,
				32,
				ink
			)
			draw_string(
				font_bold,
				Vector2(crect.position.x, crect.end.y - 10.0),
				rank + suit,
				HORIZONTAL_ALIGNMENT_RIGHT,
				cw - 8.0,
				15,
				ink
			)

func _draw_btn(r: Rect2, label: String, bg: Color, bd: Color, hovered: bool, enabled: bool, font_bold: Font) -> void:
	var fill := (bg.lightened(0.12) if hovered else bg) if enabled else Color("#18202C")
	var border := bd if enabled else Color("#334155")
	var fg := Color("#F8FAFC") if enabled else Color("#475569")
	draw_rect(r, fill, true)
	draw_rect(r, border, false, 2.0)
	draw_string(
		font_bold,
		Vector2(r.position.x, r.position.y + 27.0),
		label,
		HORIZONTAL_ALIGNMENT_CENTER,
		r.size.x,
		15,
		fg
	)
