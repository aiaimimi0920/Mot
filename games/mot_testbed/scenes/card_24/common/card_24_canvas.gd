extends Control
## Crisp 16-Bit Pixel-Art 24-Point Rational Alchemy Card Table Renderer (`TEXTURE_FILTER_NEAREST`).
## Supports interactive human play: click Left Card -> click Operator (+ - × ÷) -> click Right Card!
## Displays exact rational fractions (e.g. `8/3`, `1/3`, `24`) and full synthesis formula history!

signal combine_requested(left_slot: int, right_slot: int, op: String)

const OPS := ["+", "-", "*", "/"]
const OP_LABELS := {"+": "＋ 加", "-": "－ 减", "*": "× 乘", "/": "÷ 除"}
const SUIT_BADGES := ["♠", "♥", "♦", "♣", "★", "✦", "♛"]
const SUIT_COLORS := [
	Color("#93C5FD"),
	Color("#FDA4AF"),
	Color("#FDBA74"),
	Color("#86EFAC"),
	Color("#DDD6FE"),
	Color("#67E8F9"),
	Color("#FEF08A"),
]

var target_value: int = 24
var active_cards: Array = [] # [{slot_id, num, den, display, expr, synthesized}]
var steps_history: Array = [] # [String]
var ops_used: int = 0
var energy_remaining: int = 3
var max_energy: int = 3
var solved: bool = false

var selected_left_slot: int = 0
var selected_op: String = "+"
var hover_key: String = ""

var _card_rects: Dictionary = {} # slot_id -> Rect2
var _op_rects: Dictionary = {} # op -> Rect2

var _anim_timer: float = 0.0
var _on_anim_done: Callable = Callable()

func _ready() -> void:
	texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST
	mouse_filter = Control.MOUSE_FILTER_STOP

func sync_table(
	t_val: int,
	cards_list: Array,
	hist_list: Array,
	used: int,
	e_rem: int,
	e_max: int,
	is_solved: bool
) -> void:
	target_value = t_val
	active_cards = cards_list.duplicate(true)
	steps_history = hist_list.duplicate()
	ops_used = used
	energy_remaining = e_rem
	max_energy = maxi(e_max, e_rem)
	solved = is_solved
	var still_exists := false
	for c: Variant in active_cards:
		if int((c as Dictionary).get("slot_id", -1)) == selected_left_slot:
			still_exists = true
			break
	if not still_exists:
		selected_left_slot = 0
	queue_redraw()

func cancel_active_anim() -> void:
	_anim_timer = 0.0
	_on_anim_done = Callable()
	queue_redraw()

func play_combine_anim(dur: float, done_cb: Callable) -> void:
	selected_left_slot = 0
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
	if event is InputEventMouseMotion:
		var hk := ""
		for sid: Variant in _card_rects.keys():
			if (_card_rects[sid] as Rect2).has_point(event.position):
				hk = "card_" + str(sid)
		for op: Variant in _op_rects.keys():
			if (_op_rects[op] as Rect2).has_point(event.position):
				hk = "op_" + str(op)
		if hk != hover_key:
			hover_key = hk
			queue_redraw()
	elif event is InputEventMouseButton and event.button_index == MOUSE_BUTTON_LEFT and event.pressed:
		for op: Variant in _op_rects.keys():
			if (_op_rects[op] as Rect2).has_point(event.position):
				selected_op = str(op)
				queue_redraw()
				return
		for sid: Variant in _card_rects.keys():
			if (_card_rects[sid] as Rect2).has_point(event.position):
				var clicked_slot := int(sid)
				if selected_left_slot == 0:
					selected_left_slot = clicked_slot
					queue_redraw()
				elif selected_left_slot == clicked_slot:
					selected_left_slot = 0
					queue_redraw()
				else:
					var ls := selected_left_slot
					selected_left_slot = 0
					queue_redraw()
					combine_requested.emit(ls, clicked_slot, selected_op)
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
		"二十四点炼金台  ·  将桌面卡牌全部用完，通过 + - × ÷ 精确合成为【%d】" % target_value,
		HORIZONTAL_ALIGNMENT_LEFT,
		maxf(140.0, inner.size.x - 390.0),
		16,
		Color("#E2E8F0")
	)

	var goal_pill := Rect2(Vector2(inner.end.x - 362.0, inner.position.y + 11.0), Vector2(164.0, 32.0))
	draw_rect(goal_pill, Color("#122B22") if solved else Color("#241F10"), true)
	draw_rect(goal_pill, Color("#4ADE80") if solved else Color("#FACC15"), false, 2.0)
	var g_txt := ("★ 已凑出 %d!" % target_value) if solved else ("🎯 目标: %d 点 (%d张)" % [target_value, active_cards.size()])
	draw_string(font_bold, Vector2(goal_pill.position.x, goal_pill.position.y + 22.0), g_txt, HORIZONTAL_ALIGNMENT_CENTER, goal_pill.size.x, 14, Color("#86EFAC") if solved else Color("#FEF08A"))

	var en_pill := Rect2(Vector2(inner.end.x - 188.0, inner.position.y + 11.0), Vector2(170.0, 32.0))
	draw_rect(en_pill, Color("#162338"), true)
	draw_rect(en_pill, Color("#38BDF8"), false, 2.0)
	draw_string(font_bold, Vector2(en_pill.position.x, en_pill.position.y + 22.0), "⚗ 剩余合成: %d/%d" % [energy_remaining, max_energy], HORIZONTAL_ALIGNMENT_CENTER, en_pill.size.x, 14, Color("#BAE6FD"))

	# Felt Alchemy Table
	var table_rect := Rect2(Vector2(inner.position.x + 22.0, inner.position.y + 56.0), Vector2(inner.size.x - 44.0, inner.size.y - 94.0))
	draw_rect(table_rect, Color("#0E1C24"), true)
	draw_rect(table_rect, Color("#1E3A4C"), false, 2.5)

	# Active Cards Row
	_card_rects.clear()
	var n_cards := active_cards.size()
	var card_w := clampf(floorf((table_rect.size.x - 120.0) / 4.3), 108.0, 154.0)
	var card_h := floorf(card_w * 1.34)
	var card_gap := 20.0
	var total_w := float(maxi(1, n_cards)) * card_w + float(maxi(0, n_cards - 1)) * card_gap
	var start_x := floorf(table_rect.position.x + (table_rect.size.x - total_w) * 0.5)
	var card_y := floorf(table_rect.position.y + 38.0)

	for i: int in range(n_cards):
		var cdict: Dictionary = active_cards[i]
		var sid := int(cdict.get("slot_id", i + 1))
		var disp := str(cdict.get("display", "0"))
		var expr := str(cdict.get("expr", disp))
		var is_syn: bool = bool(cdict.get("synthesized", false))
		var is_sel: bool = (selected_left_slot == sid)
		var is_hov: bool = (hover_key == "card_" + str(sid))

		var lift := -10.0 if is_sel else (-4.0 if is_hov else 0.0)
		var crect := Rect2(Vector2(start_x + float(i) * (card_w + card_gap), card_y + lift), Vector2(card_w, card_h))
		_card_rects[sid] = crect

		var c_bg := Color("#1D2E28") if (solved and n_cards == 1) else (Color("#1F2640") if is_syn else Color("#162236"))
		if is_sel:
			c_bg = c_bg.lightened(0.14)
		var c_bd := Color("#4ADE80") if (solved and n_cards == 1) else (Color("#38BDF8") if is_sel else (Color("#FACC15") if is_syn else Color("#475569")))

		draw_rect(crect, c_bg, true)
		draw_rect(crect, c_bd, false, 3.0 if (is_sel or (solved and n_cards == 1)) else 2.0)

		var badge_idx := clampi(sid - 1, 0, SUIT_BADGES.size() - 1)
		var scol: Color = SUIT_COLORS[badge_idx]
		draw_string(font_bold, Vector2(crect.position.x + 10.0, crect.position.y + 24.0), "#%d %s" % [sid, SUIT_BADGES[badge_idx]], HORIZONTAL_ALIGNMENT_LEFT, -1, 14, scol)

		# Center Rational Value
		var val_fsize := 34 if disp.length() <= 3 else (26 if disp.length() <= 5 else 20)
		draw_string(
			font_bold,
			Vector2(crect.position.x, crect.position.y + card_h * 0.54),
			disp,
			HORIZONTAL_ALIGNMENT_CENTER,
			card_w,
			val_fsize,
			Color("#FEF08A") if is_syn else Color("#F8FAFC")
		)

		# Sub-expression tag at bottom of card
		var sub_tag := expr if is_syn else ("初始牌 #%d" % sid)
		draw_string(
			font_reg,
			Vector2(crect.position.x + 6.0, crect.end.y - 14.0),
			sub_tag,
			HORIZONTAL_ALIGNMENT_CENTER,
			card_w - 12.0,
			12,
			Color("#CBD5E1") if is_syn else Color("#94A3B8")
		)

	# Operator Selector Row (+ - * /)
	_op_rects.clear()
	var op_w := 102.0
	var op_h := 40.0
	var op_gap := 14.0
	var ops_total_w := 4.0 * op_w + 3.0 * op_gap
	var ops_x := floorf(table_rect.position.x + (table_rect.size.x - ops_total_w) * 0.5)
	var ops_y := card_y + card_h + 28.0

	for oi: int in range(OPS.size()):
		var op_s: String = OPS[oi]
		var orect := Rect2(Vector2(ops_x + float(oi) * (op_w + op_gap), ops_y), Vector2(op_w, op_h))
		_op_rects[op_s] = orect
		var active_op: bool = (selected_op == op_s)
		var hov_op: bool = (hover_key == "op_" + op_s)
		draw_rect(orect, Color("#1D4ED8") if active_op else (Color("#1E293B") if hov_op else Color("#131C2E")), true)
		draw_rect(orect, Color("#7DD3FC") if active_op else Color("#334155"), false, 2.2 if active_op else 1.5)
		draw_string(font_bold, Vector2(orect.position.x, orect.position.y + 26.0), str(OP_LABELS[op_s]), HORIZONTAL_ALIGNMENT_CENTER, op_w, 15, Color("#F8FAFC") if active_op else Color("#94A3B8"))

	# Synthesis Formula Ledger Box
	var hist_y := ops_y + op_h + 20.0
	var hist_h := table_rect.end.y - hist_y - 14.0
	if hist_h >= 54.0:
		var hbox := Rect2(Vector2(table_rect.position.x + 28.0, hist_y), Vector2(table_rect.size.x - 56.0, hist_h))
		draw_rect(hbox, Color("#0A131C"), true)
		draw_rect(hbox, Color("#1E3246"), false, 1.5)
		var h_title := "📜 合成算式轨迹：" + ("  →  ".join(steps_history) if not steps_history.is_empty() else "（尚未执行合成 · 支持任意精确分数中间态如 8/3、1/3）")
		draw_string(font_reg, Vector2(hbox.position.x + 14.0, hbox.position.y + minf(32.0, hist_h * 0.58)), h_title, HORIZONTAL_ALIGNMENT_LEFT, hbox.size.x - 28.0, 14, Color("#BAE6FD") if not steps_history.is_empty() else Color("#64748B"))

	var footer_msg := "先点选第 1 张左操作数卡牌 → 选择运算符（当前 %s）→ 再点选第 2 张右操作数卡牌合成" % str(OP_LABELS[selected_op])
	if selected_left_slot != 0:
		footer_msg = "已选左牌 #%d · 当前运算符【%s】 → 请点击另一张右操作数卡牌完成合成！" % [selected_left_slot, str(OP_LABELS[selected_op])]
	draw_string(font_reg, Vector2(inner.position.x, inner.end.y - 12.0), footer_msg, HORIZONTAL_ALIGNMENT_CENTER, inner.size.x, 13, Color("#94A3B8"))
