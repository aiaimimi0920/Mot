extends Control
## Crisp 16-Bit Pixel-Art Renderer for `迷雾魔药讨伐` (`scenes/arcane_expedition/`).
## Visualizes the 4-node misty dungeon corridor (`1..4`), pneumatic warehouse courier, explorer belt & active buff,
## Boss Seal Gate, and Local-Hub Cold Catalog badge (`180` entries cached locally, `0` bytes in `state_brief`)!

signal advance_clicked()
signal withdraw_quick_clicked(shelf_id: String)
signal brew_quick_clicked(recipe_id: String)
signal drink_clicked(item_id: String)
signal challenge_clicked()

var corridor_pos: int = 1
var boss_gate_pos: int = 4
var target_boss_name: String = "霜烬奇美拉"
var belt_items: Array = []
var active_buff_effect: String = ""
var boss_defeated: bool = false
var explorer_defeated: bool = false
var remaining_ap: int = 8
var max_ap: int = 8
var cold_entries_count: int = 180

var hover_btn: String = ""
var _btns: Array = []
var _anim_timer: float = 0.0
var _on_anim_done: Callable = Callable()

func _ready() -> void:
	texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST
	mouse_filter = Control.MOUSE_FILTER_STOP

func sync_expedition(
	pos: int,
	gate_pos: int,
	boss_name: String,
	belt: Array,
	buff: String,
	won: bool,
	lost: bool,
	rem_ap: int,
	cap_ap: int,
	cold_total: int
) -> void:
	corridor_pos = clampi(pos, 1, gate_pos)
	boss_gate_pos = maxi(2, gate_pos)
	target_boss_name = boss_name
	belt_items = belt.duplicate(true)
	active_buff_effect = buff
	boss_defeated = won
	explorer_defeated = lost
	remaining_ap = rem_ap
	max_ap = maxi(cap_ap, rem_ap)
	cold_entries_count = cold_total
	queue_redraw()

func cancel_active_anim() -> void:
	_anim_timer = 0.0
	_on_anim_done = Callable()
	queue_redraw()

func play_step_anim(dur: float, done_cb: Callable) -> void:
	_anim_timer = maxf(0.04, dur)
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
		var hb := ""
		for b_var: Variant in _btns:
			var bd: Dictionary = b_var as Dictionary
			if (bd["rect"] as Rect2).has_point(event.position):
				hb = str(bd["id"])
				break
		if hb != hover_btn:
			hover_btn = hb
			queue_redraw()
	elif event is InputEventMouseButton and event.button_index == MOUSE_BUTTON_LEFT and event.pressed:
		for b_var: Variant in _btns:
			var bd: Dictionary = b_var as Dictionary
			if (bd["rect"] as Rect2).has_point(event.position) and bool(bd.get("en", false)):
				var tp := str(bd["cb_type"])
				var arg_s := str(bd.get("arg", ""))
				if tp == "advance":
					advance_clicked.emit()
				elif tp == "withdraw":
					withdraw_quick_clicked.emit(arg_s)
				elif tp == "brew":
					brew_quick_clicked.emit(arg_s)
				elif tp == "drink":
					drink_clicked.emit(arg_s)
				elif tp == "challenge":
					challenge_clicked.emit()
				return

func _draw() -> void:
	var vp := size
	if vp.x < 160.0 or vp.y < 160.0:
		return

	var pad := 16.0
	var inner := Rect2(Vector2(pad, pad), vp - Vector2(pad * 2.0, pad * 2.0))
	draw_rect(inner, Color("#0A0F1A"), true)
	draw_rect(inner, Color("#263552"), false, 2.0)

	var font_bold := MotTestbedTheme.semibold_font()
	var font_reg := MotTestbedTheme.regular_font()

	draw_string(
		font_bold,
		Vector2(inner.position.x + 20.0, inner.position.y + 33.0),
		"迷雾魔药讨伐  ·  封印首领：【%s】" % target_boss_name,
		HORIZONTAL_ALIGNMENT_LEFT,
		maxf(140.0, inner.size.x - 420.0),
		16,
		Color("#E2E8F0")
	)

	var cold_pill := Rect2(Vector2(inner.end.x - 398.0, inner.position.y + 11.0), Vector2(204.0, 32.0))
	draw_rect(cold_pill, Color("#12263A"), true)
	draw_rect(cold_pill, Color("#38BDF8"), false, 2.0)
	draw_string(
		font_bold,
		Vector2(cold_pill.position.x, cold_pill.position.y + 22.0),
		"📚 本地冷仓: %d 条 (热态0B)" % cold_entries_count,
		HORIZONTAL_ALIGNMENT_CENTER,
		cold_pill.size.x,
		13,
		Color("#7DD3FC")
	)

	var ap_pill := Rect2(Vector2(inner.end.x - 184.0, inner.position.y + 11.0), Vector2(166.0, 32.0))
	draw_rect(ap_pill, Color("#122B22") if boss_defeated else (Color("#3B1520") if explorer_defeated else Color("#17243A")), true)
	draw_rect(ap_pill, Color("#4ADE80") if boss_defeated else (Color("#FB7185") if explorer_defeated else Color("#60A5FA")), false, 2.0)
	var ap_txt := "★ 讨伐胜利!" if boss_defeated else ("✗ 护盾反震" if explorer_defeated else ("⚡ 行动点: %d/%d" % [remaining_ap, max_ap]))
	draw_string(font_bold, Vector2(ap_pill.position.x, ap_pill.position.y + 22.0), ap_txt, HORIZONTAL_ALIGNMENT_CENTER, ap_pill.size.x, 14, Color("#F8FAFC"))

	# Top Arena: 4-Node Misty Corridor (`1..4`)
	var corr_rect := Rect2(Vector2(inner.position.x + 22.0, inner.position.y + 56.0), Vector2(inner.size.x - 44.0, 178.0))
	draw_rect(corr_rect, Color("#0E1728"), true)
	draw_rect(corr_rect, Color("#293A5A"), false, 2.0)

	var node_names: Array[String] = ["1 · 远征营地", "2 · 迷雾前廊", "3 · 符文深廊", "4 · 首领封印门"]
	var track_y := corr_rect.position.y + 92.0
	var x_start := corr_rect.position.x + 88.0
	var x_end := corr_rect.end.x - 98.0
	draw_line(Vector2(x_start, track_y), Vector2(x_end, track_y), Color("#334155"), 6.0)

	for step_i: int in range(1, boss_gate_pos + 1):
		var t := float(step_i - 1) / float(maxi(1, boss_gate_pos - 1))
		var nx := lerpf(x_start, x_end, t)
		var is_here := (corridor_pos == step_i)
		var is_gate := (step_i == boss_gate_pos)
		var tile := Rect2(Vector2(nx - 34.0, track_y - 34.0), Vector2(68.0, 68.0))
		var fill_c := Color("#1E3A8A") if is_here else (Color("#31152B") if is_gate else Color("#152033"))
		var border_c := Color("#60A5FA") if is_here else (Color("#F472B6") if is_gate else Color("#475569"))
		if is_gate and boss_defeated:
			fill_c = Color("#14532D")
			border_c = Color("#4ADE80")
		draw_rect(tile, fill_c, true)
		draw_rect(tile, border_c, false, 3.0 if (is_here or is_gate) else 2.0)

		var badge := "★" if (is_gate and boss_defeated) else ("⛩" if is_gate else str(step_i))
		draw_string(font_bold, Vector2(tile.position.x, tile.position.y + 42.0), badge, HORIZONTAL_ALIGNMENT_CENTER, tile.size.x, 22, Color("#F8FAFC"))

		var lbl_idx := mini(step_i - 1, node_names.size() - 1)
		draw_string(font_bold, Vector2(nx - 66.0, tile.end.y + 24.0), node_names[lbl_idx], HORIZONTAL_ALIGNMENT_CENTER, 132.0, 13, Color("#BAE6FD") if is_here else Color("#94A3B8"))

		if is_here:
			var hero_pill := Rect2(Vector2(nx - 48.0, tile.position.y - 30.0), Vector2(96.0, 22.0))
			draw_rect(hero_pill, Color("#0284C7"), true)
			draw_string(font_bold, Vector2(hero_pill.position.x, hero_pill.position.y + 16.0), "◆ 猎魔人", HORIZONTAL_ALIGNMENT_CENTER, hero_pill.size.x, 12, Color("#F8FAFC"))

	# Bottom Split: Left = Belt & Active Aura; Right = Quick Tactical Actions
	var bot_y := corr_rect.end.y + 14.0
	var bot_h := maxf(140.0, inner.end.y - bot_y - 16.0)
	var left_w := floorf((inner.size.x - 58.0) * 0.50)
	var belt_box := Rect2(Vector2(inner.position.x + 22.0, bot_y), Vector2(left_w, bot_h))
	var act_box := Rect2(Vector2(belt_box.end.x + 14.0, bot_y), Vector2(inner.size.x - 44.0 - left_w - 14.0, bot_h))

	draw_rect(belt_box, Color("#0D1524"), true)
	draw_rect(belt_box, Color("#263552"), false, 2.0)
	draw_rect(act_box, Color("#0D1524"), true)
	draw_rect(act_box, Color("#263552"), false, 2.0)

	_btns.clear()
	var can_act := (not boss_defeated) and (not explorer_defeated) and remaining_ap > 0

	var aura_txt := ("✦ 已激活破盾特效：【%s】" % active_buff_effect) if active_buff_effect != "" else "○ 当前未饮用任何破盾秘药（盲目进门将被护盾反震！）"
	var aura_col := Color("#4ADE80") if active_buff_effect != "" else Color("#FBBF24")
	draw_string(font_bold, Vector2(belt_box.position.x + 16.0, belt_box.position.y + 28.0), aura_txt, HORIZONTAL_ALIGNMENT_LEFT, belt_box.size.x - 32.0, 14, aura_col)

	draw_string(font_bold, Vector2(belt_box.position.x + 16.0, belt_box.position.y + 56.0), "随身腰带槽位 (%d / 3) — 点击成品可直接饮用：" % belt_items.size(), HORIZONTAL_ALIGNMENT_LEFT, belt_box.size.x - 32.0, 13, Color("#93C5FD"))

	for bi: int in range(3):
		var slot_r := Rect2(Vector2(belt_box.position.x + 16.0, belt_box.position.y + 68.0 + float(bi) * 38.0), Vector2(belt_box.size.x - 32.0, 32.0))
		if slot_r.end.y > belt_box.end.y - 8.0:
			break
		if bi < belt_items.size():
			var item_d: Dictionary = belt_items[bi] as Dictionary
			var iid := str(item_d.get("item_id", ""))
			var iname := str(item_d.get("name", iid))
			var ieff := str(item_d.get("grants_effect", ""))
			var drinkable := (ieff != "") and can_act
			var bid := "drink_%d" % bi
			var hov := (hover_btn == bid)
			draw_rect(slot_r, Color("#1D4ED8") if (drinkable and hov) else Color("#16243B"), true)
			draw_rect(slot_r, Color("#60A5FA") if drinkable else Color("#3B4D6B"), false, 1.5)
			var tag := (" [点击饮用 → %s]" % ieff) if ieff != "" else " [炼金素材]"
			draw_string(font_bold, Vector2(slot_r.position.x + 10.0, slot_r.position.y + 21.0), "• %s%s" % [iname, tag], HORIZONTAL_ALIGNMENT_LEFT, slot_r.size.x - 20.0, 13, Color("#F8FAFC"))
			if drinkable:
				_btns.append({"id": bid, "rect": slot_r, "cb_type": "drink", "arg": iid, "en": true})
		else:
			draw_rect(slot_r, Color("#101827"), true)
			draw_rect(slot_r, Color("#1E293B"), false, 1.0)
			draw_string(font_reg, Vector2(slot_r.position.x + 10.0, slot_r.position.y + 21.0), "（空腰带槽位）", HORIZONTAL_ALIGNMENT_LEFT, slot_r.size.x - 20.0, 12, Color("#475569"))

	# Right Box: Manual Quick Action Buttons
	draw_string(font_bold, Vector2(act_box.position.x + 16.0, act_box.position.y + 28.0), "战术动作面板（气动传物管支持边推进回廊、边远程调取仓库）：", HORIZONTAL_ALIGNMENT_LEFT, act_box.size.x - 32.0, 14, Color("#93C5FD"))

	var bw := floorf((act_box.size.x - 42.0) * 0.5)
	var bh := 36.0
	var r1_y := act_box.position.y + 44.0
	var r2_y := r1_y + 44.0
	var r3_y := r2_y + 44.0

	var quick_defs := [
		{"id": "adv", "rect": Rect2(Vector2(act_box.position.x + 16.0, r1_y), Vector2(bw, bh)), "label": "▶ 推进回廊 (+1格)", "cb_type": "advance", "arg": "", "en": can_act and corridor_pos < boss_gate_pos},
		{"id": "gate", "rect": Rect2(Vector2(act_box.position.x + 26.0 + bw, r1_y), Vector2(bw, bh)), "label": "⚔ 进门讨伐首领", "cb_type": "challenge", "arg": "", "en": can_act and corridor_pos == boss_gate_pos},
		{"id": "w_b17", "rect": Rect2(Vector2(act_box.position.x + 16.0, r2_y), Vector2(bw, bh)), "label": "📦 取货架 B-17 (圣光)", "cb_type": "withdraw", "arg": "B-17", "en": can_act and belt_items.size() < 3},
		{"id": "w_m06", "rect": Rect2(Vector2(act_box.position.x + 26.0 + bw, r2_y), Vector2(bw, bh)), "label": "🌿 取 M-06 月光凝露", "cb_type": "withdraw", "arg": "M-06", "en": can_act and belt_items.size() < 3},
		{"id": "w_m19", "rect": Rect2(Vector2(act_box.position.x + 16.0, r3_y), Vector2(bw, bh)), "label": "✨ 取 M-19 棱镜星尘", "cb_type": "withdraw", "arg": "M-19", "en": can_act and belt_items.size() < 3},
		{"id": "b_r88", "rect": Rect2(Vector2(act_box.position.x + 26.0 + bw, r3_y), Vector2(bw, bh)), "label": "⚗ 炼制 R-88 星辉药", "cb_type": "brew", "arg": "R-88", "en": can_act},
	]
	for qd_var: Variant in quick_defs:
		var qd: Dictionary = qd_var as Dictionary
		var qr: Rect2 = qd["rect"]
		if qr.end.y > act_box.end.y - 6.0:
			continue
		_btns.append(qd)
		var en_q := bool(qd["en"])
		var hov_q := (hover_btn == str(qd["id"]))
		draw_rect(qr, Color("#1D4ED8") if (en_q and hov_q) else (Color("#18263E") if en_q else Color("#121826")), true)
		draw_rect(qr, Color("#60A5FA") if en_q else Color("#28354D"), false, 1.5)
		draw_string(font_bold, Vector2(qr.position.x, qr.position.y + 23.0), str(qd["label"]), HORIZONTAL_ALIGNMENT_CENTER, qr.size.x, 13, Color("#F8FAFC") if en_q else Color("#475569"))
