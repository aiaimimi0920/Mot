extends Control
## Crisp 16-Bit Pixel-Art Uncalibrated Water Jugs Renderer (`TEXTURE_FILTER_NEAREST`).
## Displays 2 glass flasks with animated liquid levels, 1-click human buttons (装满 / 倒空 / 倒入另一瓶),
## and step-by-step conservation history!

signal fill_clicked(jug_id: int)
signal empty_clicked(jug_id: int)
signal pour_clicked(from_jug: int, to_jug: int)

var cap_a: int = 5
var cap_b: int = 3
var vol_a: int = 0
var vol_b: int = 0
var target_liters: int = 4
var target_mode: String = "either"
var ops_used: int = 0
var remaining_ops: int = 8
var max_ops: int = 8
var solved: bool = false
var history_steps: Array = []

var hover_btn: String = ""
var _btns: Array = [] # [{id:String, rect:Rect2, cb_type:String, arg1:int, arg2:int}]
var _anim_timer: float = 0.0
var _on_anim_done: Callable = Callable()

func _ready() -> void:
	texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST
	mouse_filter = Control.MOUSE_FILTER_STOP

func sync_jugs(
	ca: int,
	cb: int,
	va: int,
	vb: int,
	t_lit: int,
	t_mode: String,
	used: int,
	rem: int,
	cap_ops: int,
	is_solved: bool,
	hist: Array
) -> void:
	cap_a = maxi(1, ca)
	cap_b = maxi(1, cb)
	vol_a = va
	vol_b = vb
	target_liters = t_lit
	target_mode = t_mode
	ops_used = used
	remaining_ops = rem
	max_ops = maxi(cap_ops, rem)
	solved = is_solved
	history_steps = hist.duplicate()
	queue_redraw()

func cancel_active_anim() -> void:
	_anim_timer = 0.0
	_on_anim_done = Callable()
	queue_redraw()

func play_water_anim(dur: float, done_cb: Callable) -> void:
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
			if (bd["rect"] as Rect2).has_point(event.position):
				var tp := str(bd["cb_type"])
				if tp == "fill":
					fill_clicked.emit(int(bd["arg1"]))
				elif tp == "empty":
					empty_clicked.emit(int(bd["arg1"]))
				elif tp == "pour":
					pour_clicked.emit(int(bd["arg1"]), int(bd["arg2"]))
				return

func _target_desc() -> String:
	match target_mode:
		"jug_1":
			return "1号大瓶内恰好 %d 升" % target_liters
		"jug_2":
			return "2号小瓶内恰好 %d 升" % target_liters
		"total_sum":
			return "两瓶合计恰好 %d 升" % target_liters
		_:
			return "任一水瓶内恰好 %d 升" % target_liters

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
		"量水壶谜题 (%dL & %dL 无刻度容器)  ·  目标：%s" % [cap_a, cap_b, _target_desc()],
		HORIZONTAL_ALIGNMENT_LEFT,
		maxf(140.0, inner.size.x - 390.0),
		16,
		Color("#E2E8F0")
	)

	var goal_pill := Rect2(Vector2(inner.end.x - 362.0, inner.position.y + 11.0), Vector2(164.0, 32.0))
	draw_rect(goal_pill, Color("#122B22") if solved else Color("#152538"), true)
	draw_rect(goal_pill, Color("#4ADE80") if solved else Color("#38BDF8"), false, 2.0)
	draw_string(font_bold, Vector2(goal_pill.position.x, goal_pill.position.y + 22.0), "★ 计量达成!" if solved else ("💧 目标: %d 升" % target_liters), HORIZONTAL_ALIGNMENT_CENTER, goal_pill.size.x, 14, Color("#86EFAC") if solved else Color("#BAE6FD"))

	var op_pill := Rect2(Vector2(inner.end.x - 188.0, inner.position.y + 11.0), Vector2(170.0, 32.0))
	draw_rect(op_pill, Color("#162338"), true)
	draw_rect(op_pill, Color("#38BDF8"), false, 2.0)
	draw_string(font_bold, Vector2(op_pill.position.x, op_pill.position.y + 22.0), "⚡ 剩余步数: %d/%d" % [remaining_ops, max_ops], HORIZONTAL_ALIGNMENT_CENTER, op_pill.size.x, 14, Color("#BAE6FD"))

	var arena := Rect2(Vector2(inner.position.x + 22.0, inner.position.y + 56.0), Vector2(inner.size.x - 44.0, inner.size.y - 94.0))
	draw_rect(arena, Color("#0E1626"), true)
	draw_rect(arena, Color("#293957"), false, 2.0)

	_btns.clear()
	var max_cap := maxi(cap_a, cap_b)
	var max_jug_h := clampf(arena.size.y - 190.0, 130.0, 260.0)
	var floor_y := arena.position.y + 54.0 + max_jug_h

	var jug_specs := [
		{"id": 1, "title": "1号大瓶（满容 %dL）" % cap_a, "cap": cap_a, "vol": vol_a, "cx": arena.position.x + arena.size.x * 0.30, "other": 2},
		{"id": 2, "title": "2号小瓶（满容 %dL）" % cap_b, "cap": cap_b, "vol": vol_b, "cx": arena.position.x + arena.size.x * 0.70, "other": 1},
	]

	for js_var: Variant in jug_specs:
		var js: Dictionary = js_var as Dictionary
		var jid := int(js["id"])
		var jcap := int(js["cap"])
		var jvol := int(js["vol"])
		var cx := float(js["cx"])
		var jh := floorf(max_jug_h * (0.55 + 0.45 * float(jcap) / float(max_cap)))
		var jw := 136.0 if jid == 1 else 118.0
		var jrect := Rect2(Vector2(floorf(cx - jw * 0.5), floorf(floor_y - jh)), Vector2(jw, jh))

		draw_string(font_bold, Vector2(cx - 110.0, arena.position.y + 30.0), str(js["title"]), HORIZONTAL_ALIGNMENT_CENTER, 220.0, 16, Color("#93C5FD"))

		# Glass body (uncalibrated: no tick marks!)
		draw_rect(jrect, Color("#111C2E"), true)
		if jvol > 0:
			var fill_ratio := clampf(float(jvol) / float(jcap), 0.0, 1.0)
			var wh := floorf((jh - 8.0) * fill_ratio)
			var wrect := Rect2(Vector2(jrect.position.x + 4.0, jrect.end.y - 4.0 - wh), Vector2(jw - 8.0, wh))
			var hit_goal: bool = (solved and (jvol == target_liters or (target_mode == "total_sum" and vol_a + vol_b == target_liters)))
			draw_rect(wrect, Color("#10B981") if hit_goal else Color("#0284C7"), true)
			draw_rect(Rect2(wrect.position, Vector2(wrect.size.x, minf(5.0, wh))), Color("#6EE7B7") if hit_goal else Color("#7DD3FC"), true)

		# Open-top U-bezel glass walls
		var wall_col := Color("#4ADE80") if (solved and jvol == target_liters) else Color("#64748B")
		draw_rect(jrect, wall_col, false, 3.0)
		draw_line(jrect.position + Vector2(3, 0), jrect.position + Vector2(jw - 3, 0), Color("#1E293B"), 3.0)

		# Center Liquid Readout
		draw_string(font_bold, Vector2(jrect.position.x, jrect.position.y + jh * 0.52), "%d / %d L" % [jvol, jcap], HORIZONTAL_ALIGNMENT_CENTER, jw, 22, Color("#F8FAFC"))

		# 3 Action Buttons per Jug
		var btn_y := floor_y + 18.0
		var bw := 78.0
		var bh := 34.0
		var b_fill := Rect2(Vector2(cx - 124.0, btn_y), Vector2(bw, bh))
		var b_emp := Rect2(Vector2(cx - 39.0, btn_y), Vector2(bw, bh))
		var b_pour := Rect2(Vector2(cx + 46.0, btn_y), Vector2(bw + 10.0, bh))

		var specs_b := [
			{"id": "fill_%d" % jid, "rect": b_fill, "label": "装满", "cb_type": "fill", "arg1": jid, "arg2": 0, "en": jvol < jcap},
			{"id": "emp_%d" % jid, "rect": b_emp, "label": "倒空", "cb_type": "empty", "arg1": jid, "arg2": 0, "en": jvol > 0},
			{"id": "pour_%d" % jid, "rect": b_pour, "label": ("→%d号瓶" % int(js["other"])), "cb_type": "pour", "arg1": jid, "arg2": int(js["other"]), "en": jvol > 0},
		]
		for sb_var: Variant in specs_b:
			var sb: Dictionary = sb_var as Dictionary
			_btns.append(sb)
			var r_b: Rect2 = sb["rect"]
			var en: bool = bool(sb["en"]) and remaining_ops > 0
			var hov: bool = (hover_btn == str(sb["id"]))
			draw_rect(r_b, Color("#1D4ED8") if (en and hov) else (Color("#1B2840") if en else Color("#141B29")), true)
			draw_rect(r_b, Color("#60A5FA") if en else Color("#2B384E"), false, 1.5)
			draw_string(font_bold, Vector2(r_b.position.x, r_b.position.y + 22.0), str(sb["label"]), HORIZONTAL_ALIGNMENT_CENTER, r_b.size.x, 13, Color("#F8FAFC") if en else Color("#475569"))

	# Step Trajectory Box
	var h_top := floor_y + 66.0
	var h_height := arena.end.y - h_top - 12.0
	if h_height >= 44.0:
		var hrect := Rect2(Vector2(arena.position.x + 24.0, h_top), Vector2(arena.size.x - 48.0, h_height))
		draw_rect(hrect, Color("#0A101D"), true)
		draw_rect(hrect, Color("#1E2D47"), false, 1.5)
		var tail: Array = history_steps.slice(maxi(0, history_steps.size() - 7))
		var htxt := "💧 倒水轨迹：" + (" → ".join(tail) if not tail.is_empty() else "(0, 0) 初始空瓶")
		draw_string(font_reg, Vector2(hrect.position.x + 14.0, hrect.position.y + minf(28.0, h_height * 0.62)), htxt, HORIZONTAL_ALIGNMENT_LEFT, hrect.size.x - 28.0, 14, Color("#BAE6FD"))

	draw_string(font_reg, Vector2(inner.position.x, inner.end.y - 12.0), "无刻度容器仅支持：装满整瓶、倒空整瓶、或互倒至一瓶满/一瓶空", HORIZONTAL_ALIGNMENT_CENTER, inner.size.x, 13, Color("#94A3B8"))
