extends Control
## Crisp 16-Bit Pixel-Art 4-Town Overland Trade Map & Market Ledger Renderer (`TEXTURE_FILTER_NEAREST`).
## Left half: Overland 4-Town road map with travel-day badges and animated merchant wagon.
## Right half: Active Town Market buy/sell buttons + all-town price comparison board!

signal buy_one_clicked(good_id: String)
signal sell_one_clicked(good_id: String)
signal travel_town_clicked(town_id: int)

const GOOD_ORDER := ["herbs", "iron", "gems", "tribute"]
const GOOD_META := {
	"herbs": {"name": "药草", "tex": "sym_leaf", "color": Color("#4ADE80")},
	"iron": {"name": "精铁", "tex": "good_iron", "color": Color("#CBD5E1")},
	"gems": {"name": "宝石", "tex": "sym_gem", "color": Color("#38BDF8")},
	"tribute": {"name": "皇家贡品", "tex": "sym_crown", "color": Color("#FACC15")},
}
const TOWN_NAMES := {
	1: "1·风车镇",
	2: "2·铁炉堡",
	3: "3·翡翠港",
	4: "4·王都集市",
}

var current_town_id: int = 1
var gold: int = 50
var days_remaining: int = 3
var max_days: int = 3
var wagon_cap: int = 5
var wagon_used: int = 0
var cargo: Dictionary = {} # good_id -> qty
var markets: Dictionary = {} # town_id -> {good_id -> {buy, sell, stock}}
var road_days: Dictionary = {} # "1_2" -> days

var hover_key: String = ""
var _buy_rects: Dictionary = {}
var _sell_rects: Dictionary = {}
var _town_rects: Dictionary = {}
var _anim_timer: float = 0.0
var _on_anim_done: Callable = Callable()

func _ready() -> void:
	texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST
	mouse_filter = Control.MOUSE_FILTER_STOP

func sync_merchant(
	t_id: int,
	cur_gold: int,
	d_rem: int,
	d_max: int,
	w_cap: int,
	w_used: int,
	cur_cargo: Dictionary,
	all_markets: Dictionary,
	roads: Dictionary
) -> void:
	current_town_id = t_id
	gold = cur_gold
	days_remaining = d_rem
	max_days = maxi(d_max, d_rem)
	wagon_cap = w_cap
	wagon_used = w_used
	cargo = cur_cargo.duplicate(true)
	markets = all_markets.duplicate(true)
	road_days = roads.duplicate(true)
	queue_redraw()

func cancel_active_anim() -> void:
	_anim_timer = 0.0
	_on_anim_done = Callable()
	queue_redraw()

func play_trade_anim(dur: float, done_cb: Callable) -> void:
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
		var nk := ""
		for gid in _buy_rects.keys():
			if (_buy_rects[gid] as Rect2).has_point(event.position):
				nk = "buy_" + str(gid)
		for gid in _sell_rects.keys():
			if (_sell_rects[gid] as Rect2).has_point(event.position):
				nk = "sell_" + str(gid)
		for tid in _town_rects.keys():
			if (_town_rects[tid] as Rect2).has_point(event.position):
				nk = "town_" + str(tid)
		if nk != hover_key:
			hover_key = nk
			queue_redraw()
	elif event is InputEventMouseButton and event.button_index == MOUSE_BUTTON_LEFT and event.pressed:
		for gid in _buy_rects.keys():
			if (_buy_rects[gid] as Rect2).has_point(event.position):
				buy_one_clicked.emit(str(gid))
				return
		for gid in _sell_rects.keys():
			if (_sell_rects[gid] as Rect2).has_point(event.position):
				sell_one_clicked.emit(str(gid))
				return
		for tid in _town_rects.keys():
			if (_town_rects[tid] as Rect2).has_point(event.position) and int(tid) != current_town_id:
				travel_town_clicked.emit(int(tid))
				return

func _road_cost(a: int, b: int) -> int:
	if a == b:
		return 0
	var k := "%d_%d" % [mini(a, b), maxi(a, b)]
	return int(road_days.get(k, 99))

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
		Vector2(inner.position.x + 18.0, inner.position.y + 32.0),
		"城镇行商套利 · 驻留【%s】（买卖 0 天 · 到期仅计现金）" % str(TOWN_NAMES.get(current_town_id, "")),
		HORIZONTAL_ALIGNMENT_LEFT,
		maxf(120.0, inner.size.x - 532.0),
		15,
		Color("#E2E8F0")
	)

	# Top-right Gold, Wagon, Days Pills
	var day_pill := Rect2(Vector2(inner.end.x - 498.0, inner.position.y + 11.0), Vector2(146.0, 32.0))
	draw_rect(day_pill, Color("#182438"), true)
	draw_rect(day_pill, Color("#38BDF8"), false, 2.0)
	draw_string(font_bold, Vector2(day_pill.position.x, day_pill.position.y + 22.0), "⏳ 剩余: %d/%d 天" % [days_remaining, max_days], HORIZONTAL_ALIGNMENT_CENTER, day_pill.size.x, 14, Color("#BAE6FD"))

	var wag_pill := Rect2(Vector2(inner.end.x - 342.0, inner.position.y + 11.0), Vector2(148.0, 32.0))
	draw_rect(wag_pill, Color("#241B14"), true)
	draw_rect(wag_pill, Color("#FB923C"), false, 2.0)
	draw_string(font_bold, Vector2(wag_pill.position.x, wag_pill.position.y + 22.0), "🚚 马车: %d/%d 格" % [wagon_used, wagon_cap], HORIZONTAL_ALIGNMENT_CENTER, wag_pill.size.x, 14, Color("#FED7AA"))

	var gold_pill := Rect2(Vector2(inner.end.x - 184.0, inner.position.y + 11.0), Vector2(166.0, 32.0))
	draw_rect(gold_pill, Color("#26200F"), true)
	draw_rect(gold_pill, Color("#FACC15"), false, 2.0)
	draw_string(font_bold, Vector2(gold_pill.position.x, gold_pill.position.y + 22.0), "🪙 现金: %d 金" % gold, HORIZONTAL_ALIGNMENT_CENTER, gold_pill.size.x, 15, Color("#FEF08A"))

	# Split Content: Left Overland Map (42%) | Right Market & Price Matrix (58%)
	var body_top := inner.position.y + 54.0
	var body_h := inner.size.y - 68.0
	var map_w := floorf((inner.size.x - 48.0) * 0.41)
	var map_rect := Rect2(Vector2(inner.position.x + 16.0, body_top), Vector2(map_w, body_h))
	var mkt_rect := Rect2(Vector2(map_rect.end.x + 14.0, body_top), Vector2(inner.end.x - map_rect.end.x - 30.0, body_h))

	draw_rect(map_rect, Color("#101726"), true)
	draw_rect(map_rect, Color("#2B3B59"), false, 2.0)
	draw_string(font_bold, Vector2(map_rect.position.x + 14.0, map_rect.position.y + 26.0), "🗺 四城商路图（点击城镇出发赶路）", HORIZONTAL_ALIGNMENT_LEFT, -1, 15, Color("#93C5FD"))

	var node_centers := {
		1: Vector2(map_rect.position.x + map_rect.size.x * 0.24, map_rect.position.y + map_rect.size.y * 0.28),
		2: Vector2(map_rect.position.x + map_rect.size.x * 0.76, map_rect.position.y + map_rect.size.y * 0.28),
		3: Vector2(map_rect.position.x + map_rect.size.x * 0.24, map_rect.position.y + map_rect.size.y * 0.75),
		4: Vector2(map_rect.position.x + map_rect.size.x * 0.76, map_rect.position.y + map_rect.size.y * 0.75),
	}

	# Draw Road Edges & Travel Day Labels
	var edges := [[1, 2], [2, 3], [1, 3], [2, 4], [3, 4]]
	for e in edges:
		var a := int(e[0])
		var b := int(e[1])
		var pa: Vector2 = node_centers[a]
		var pb: Vector2 = node_centers[b]
		var dcost := _road_cost(a, b)
		var reachable := ((a == current_town_id or b == current_town_id) and dcost <= days_remaining)
		draw_line(pa, pb, Color("#38BDF8") if reachable else Color("#334155"), 2.5 if reachable else 1.5)
		var mid := (pa + pb) * 0.5
		var badge := Rect2(mid - Vector2(24, 11), Vector2(48, 22))
		draw_rect(badge, Color("#0F172A"), true)
		draw_rect(badge, Color("#38BDF8") if reachable else Color("#475569"), false, 1.0)
		draw_string(font_bold, Vector2(badge.position.x, badge.position.y + 16.0), "%d天" % dcost, HORIZONTAL_ALIGNMENT_CENTER, 48.0, 12, Color("#E0F2FE") if reachable else Color("#94A3B8"))

	_town_rects.clear()
	var tex_castle := MotPixelArt.get_tex("town_castle")
	var tex_wagon := MotPixelArt.get_tex("merchant_wagon")

	for tid: int in [1, 2, 3, 4]:
		var cpos: Vector2 = node_centers[tid]
		var card := Rect2(cpos - Vector2(62, 44), Vector2(124, 88))
		_town_rects[tid] = card
		var is_here: bool = (tid == current_town_id)
		var d_need := _road_cost(current_town_id, tid)
		var can_go: bool = (not is_here) and (d_need <= days_remaining)

		var tbg := Color("#162E2A") if is_here else (Color("#1B2842") if hover_key == "town_" + str(tid) and can_go else Color("#151E30"))
		var tbd := Color("#4ADE80") if is_here else (Color("#7DD3FC") if can_go else Color("#334155"))
		draw_rect(card, tbg, true)
		draw_rect(card, tbd, false, 2.5 if is_here else 1.5)

		if tex_castle != null:
			draw_texture_rect(tex_castle, Rect2(Vector2(card.position.x + 12.0, card.position.y + 10.0), Vector2(30.0, 30.0)), false)
		if is_here and tex_wagon != null:
			draw_texture_rect(tex_wagon, Rect2(Vector2(card.end.x - 40.0, card.position.y + 10.0), Vector2(28.0, 28.0)), false)

		draw_string(font_bold, Vector2(card.position.x, card.position.y + 58.0), str(TOWN_NAMES[tid]), HORIZONTAL_ALIGNMENT_CENTER, card.size.x, 14, Color("#F8FAFC"))
		var sub := "● 当前所在" if is_here else (("程 %d 天" % d_need) if can_go else ("需 %d 天 (不可达)" % d_need))
		draw_string(font_reg, Vector2(card.position.x, card.position.y + 77.0), sub, HORIZONTAL_ALIGNMENT_CENTER, card.size.x, 12, Color("#4ADE80") if is_here else (Color("#93C5FD") if can_go else Color("#64748B")))

	# Right Panel: Current Town Trading Counter + 4-Town Price Reference Matrix
	draw_rect(mkt_rect, Color("#101726"), true)
	draw_rect(mkt_rect, Color("#2B3B59"), false, 2.0)
	draw_string(font_bold, Vector2(mkt_rect.position.x + 14.0, mkt_rect.position.y + 26.0), "⚖ 当前集市交易柜台（%s）" % str(TOWN_NAMES.get(current_town_id, "")), HORIZONTAL_ALIGNMENT_LEFT, -1, 15, Color("#FDE047"))

	_buy_rects.clear()
	_sell_rects.clear()
	var cur_m: Dictionary = markets.get(current_town_id, {})
	var row_y := mkt_rect.position.y + 38.0
	var row_h := 46.0

	for i in range(GOOD_ORDER.size()):
		var gid: String = GOOD_ORDER[i]
		var meta: Dictionary = GOOD_META[gid]
		var entry: Dictionary = cur_m.get(gid, {"buy": 99, "sell": 1, "stock": 0})
		var b_price := int(entry.get("buy", 99))
		var s_price := int(entry.get("sell", 1))
		var stk := int(entry.get("stock", 0))
		var held := int(cargo.get(gid, 0))

		var rrect := Rect2(Vector2(mkt_rect.position.x + 12.0, row_y + float(i) * (row_h + 6.0)), Vector2(mkt_rect.size.x - 24.0, row_h))
		draw_rect(rrect, Color("#162034"), true)
		draw_rect(rrect, Color("#2A3A59"), false, 1.0)

		var gtex := MotPixelArt.get_tex(str(meta["tex"]))
		if gtex != null:
			draw_texture_rect(gtex, Rect2(Vector2(rrect.position.x + 10.0, rrect.position.y + 9.0), Vector2(28.0, 28.0)), false)
		draw_string(font_bold, Vector2(rrect.position.x + 44.0, rrect.position.y + 29.0), str(meta["name"]), HORIZONTAL_ALIGNMENT_LEFT, -1, 15, meta["color"])
		draw_string(font_reg, Vector2(rrect.position.x + 126.0, rrect.position.y + 29.0), "库存:%d  已载:%d" % [stk, held], HORIZONTAL_ALIGNMENT_LEFT, -1, 13, Color("#CBD5E1"))

		var brect := Rect2(Vector2(rrect.end.x - 196.0, rrect.position.y + 7.0), Vector2(90.0, 32.0))
		var srect := Rect2(Vector2(rrect.end.x - 98.0, rrect.position.y + 7.0), Vector2(88.0, 32.0))
		_buy_rects[gid] = brect
		_sell_rects[gid] = srect

		var can_b := (stk > 0 and wagon_used < wagon_cap and gold >= b_price)
		var can_s := (held > 0)

		draw_rect(brect, Color("#1D4ED8") if can_b else Color("#182030"), true)
		draw_rect(brect, Color("#60A5FA") if can_b else Color("#334155"), false, 1.5)
		draw_string(font_bold, Vector2(brect.position.x, brect.position.y + 21.0), "买 %d金" % b_price, HORIZONTAL_ALIGNMENT_CENTER, brect.size.x, 13, Color("#F8FAFC") if can_b else Color("#475569"))

		draw_rect(srect, Color("#15803D") if can_s else Color("#182030"), true)
		draw_rect(srect, Color("#4ADE80") if can_s else Color("#334155"), false, 1.5)
		draw_string(font_bold, Vector2(srect.position.x, srect.position.y + 21.0), "卖 %d金" % s_price, HORIZONTAL_ALIGNMENT_CENTER, srect.size.x, 13, Color("#DCFCE7") if can_s else Color("#475569"))

	# Bottom Price Intelligence Matrix across all 4 Towns (Buy / Sell)
	var mat_y := row_y + 4.0 * (row_h + 6.0) + 12.0
	var mat_h := mkt_rect.end.y - mat_y - 10.0
	if mat_h >= 96.0:
		var mat_rect := Rect2(Vector2(mkt_rect.position.x + 12.0, mat_y), Vector2(mkt_rect.size.x - 24.0, mat_h))
		draw_rect(mat_rect, Color("#0D1320"), true)
		draw_rect(mat_rect, Color("#24324D"), false, 1.0)
		draw_string(font_bold, Vector2(mat_rect.position.x + 10.0, mat_rect.position.y + 22.0), "📊 四城行情情报（买价 / 收购卖价）", HORIZONTAL_ALIGNMENT_LEFT, -1, 13, Color("#93C5FD"))

		var col_w := (mat_rect.size.x - 94.0) / 4.0
		for tid: int in [1, 2, 3, 4]:
			var cx := mat_rect.position.x + 88.0 + float(tid - 1) * col_w
			draw_string(font_bold, Vector2(cx, mat_rect.position.y + 42.0), str(TOWN_NAMES[tid]), HORIZONTAL_ALIGNMENT_CENTER, col_w, 12, Color("#4ADE80") if tid == current_town_id else Color("#94A3B8"))

		var line_step := clampf((mat_h - 52.0) / 4.0, 18.0, 28.0)
		for gi in range(GOOD_ORDER.size()):
			var gid2: String = GOOD_ORDER[gi]
			var ly := mat_rect.position.y + 62.0 + float(gi) * line_step
			draw_string(font_bold, Vector2(mat_rect.position.x + 10.0, ly), str(GOOD_META[gid2]["name"]), HORIZONTAL_ALIGNMENT_LEFT, -1, 12, GOOD_META[gid2]["color"])
			for tid: int in [1, 2, 3, 4]:
				var tm: Dictionary = markets.get(tid, {}).get(gid2, {})
				var cx := mat_rect.position.x + 88.0 + float(tid - 1) * col_w
				var cell_txt := "%d / %d" % [int(tm.get("buy", 0)), int(tm.get("sell", 0))]
				draw_string(font_reg, Vector2(cx, ly), cell_txt, HORIZONTAL_ALIGNMENT_CENTER, col_w, 12, Color("#E2E8F0"))
