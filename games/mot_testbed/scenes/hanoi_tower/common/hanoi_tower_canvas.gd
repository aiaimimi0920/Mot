extends Control
## Crisp 16-Bit Pixel-Art Tower of Hanoi Renderer (`TEXTURE_FILTER_NEAREST`).
## Supports click-peg-to-pick-top-disk -> click-target-peg-to-drop human play,
## live hover legality preview, and smooth arc/drop pulse animations!

signal move_disk_requested(from_peg: int, to_peg: int)

const PEG_TITLES := {
	1: "1号柱 (A·起始)",
	2: "2号柱 (B·中转)",
	3: "3号柱 (C·目标)",
}
const DISK_PALETTE := {
	1: {"fill": Color("#38BDF8"), "light": Color("#BAE6FD"), "border": Color("#0284C7"), "name": "1号小环"},
	2: {"fill": Color("#4ADE80"), "light": Color("#BBF7D0"), "border": Color("#16A34A"), "name": "2号中环"},
	3: {"fill": Color("#FACC15"), "light": Color("#FEF08A"), "border": Color("#CA8A04"), "name": "3号大环"},
	4: {"fill": Color("#FB7185"), "light": Color("#FECDD3"), "border": Color("#E11D48"), "name": "4号底环"},
}

var num_disks: int = 3
var target_peg: int = 3
var pegs: Dictionary = {1: [3, 2, 1], 2: [], 3: []} # bottom-to-top arrays
var moves_used: int = 0
var remaining_moves: int = 10
var max_moves: int = 10
var solved: bool = false

var selected_peg: int = 0
var hover_peg: int = 0
var _peg_rects: Dictionary = {} # 1..3 -> Rect2

var _anim_to_peg: int = 0
var _anim_timer: float = 0.0
var _on_anim_done: Callable = Callable()

func _ready() -> void:
	texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST
	mouse_filter = Control.MOUSE_FILTER_STOP

func sync_towers(
	n_disks: int,
	t_peg: int,
	peg_map: Dictionary,
	used: int,
	rem: int,
	cap: int,
	is_solved: bool
) -> void:
	num_disks = clampi(n_disks, 2, 4)
	target_peg = clampi(t_peg, 1, 3)
	pegs = {
		1: (peg_map.get(1, []) as Array).duplicate(),
		2: (peg_map.get(2, []) as Array).duplicate(),
		3: (peg_map.get(3, []) as Array).duplicate(),
	}
	moves_used = used
	remaining_moves = rem
	max_moves = maxi(cap, rem)
	solved = is_solved
	if selected_peg != 0 and (pegs.get(selected_peg, []) as Array).is_empty():
		selected_peg = 0
	queue_redraw()

func cancel_active_anim() -> void:
	_anim_timer = 0.0
	_anim_to_peg = 0
	_on_anim_done = Callable()
	queue_redraw()

func play_move_anim(to_peg: int, dur: float, done_cb: Callable) -> void:
	selected_peg = 0
	_anim_to_peg = to_peg
	_anim_timer = maxf(0.04, dur)
	_on_anim_done = done_cb
	queue_redraw()

func _process(delta: float) -> void:
	if _anim_timer > 0.0:
		_anim_timer = maxf(0.0, _anim_timer - delta)
		queue_redraw()
		if _anim_timer <= 0.0:
			_anim_to_peg = 0
			var cb := _on_anim_done
			_on_anim_done = Callable()
			if cb.is_valid():
				cb.call()

func _can_drop(from_p: int, to_p: int) -> bool:
	if from_p == to_p or from_p < 1 or to_p < 1:
		return false
	var src: Array = pegs.get(from_p, [])
	if src.is_empty():
		return false
	var dst: Array = pegs.get(to_p, [])
	if dst.is_empty():
		return true
	return int(src[-1]) < int(dst[-1])

func _gui_input(event: InputEvent) -> void:
	if event is InputEventMouseMotion:
		var hp := 0
		for p: int in [1, 2, 3]:
			if _peg_rects.has(p) and (_peg_rects[p] as Rect2).has_point(event.position):
				hp = p
				break
		if hp != hover_peg:
			hover_peg = hp
			queue_redraw()
	elif event is InputEventMouseButton and event.button_index == MOUSE_BUTTON_LEFT and event.pressed:
		var clicked_p := 0
		for p: int in [1, 2, 3]:
			if _peg_rects.has(p) and (_peg_rects[p] as Rect2).has_point(event.position):
				clicked_p = p
				break
		if clicked_p == 0:
			if selected_peg != 0:
				selected_peg = 0
				queue_redraw()
			return
		if selected_peg == 0:
			if not (pegs.get(clicked_p, []) as Array).is_empty():
				selected_peg = clicked_p
				queue_redraw()
		elif selected_peg == clicked_p:
			selected_peg = 0
			queue_redraw()
		else:
			var fp := selected_peg
			selected_peg = 0
			queue_redraw()
			move_disk_requested.emit(fp, clicked_p)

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
		"汉诺塔 %d环  ·  每次仅移柱顶 1 环，大环不可压小环（目标全移至 %d号柱）" % [num_disks, target_peg],
		HORIZONTAL_ALIGNMENT_LEFT,
		maxf(140.0, inner.size.x - 390.0),
		16,
		Color("#E2E8F0")
	)

	var goal_pill := Rect2(Vector2(inner.end.x - 362.0, inner.position.y + 11.0), Vector2(164.0, 32.0))
	draw_rect(goal_pill, Color("#122B22") if solved else Color("#182235"), true)
	draw_rect(goal_pill, Color("#4ADE80") if solved else Color("#A78BFA"), false, 2.0)
	var target_cnt := (pegs.get(target_peg, []) as Array).size()
	var goal_txt := "★ 移塔完成!" if solved else ("🗼 目标柱: %d / %d 环" % [target_cnt, num_disks])
	draw_string(font_bold, Vector2(goal_pill.position.x, goal_pill.position.y + 22.0), goal_txt, HORIZONTAL_ALIGNMENT_CENTER, goal_pill.size.x, 14, Color("#86EFAC") if solved else Color("#DDD6FE"))

	var move_pill := Rect2(Vector2(inner.end.x - 188.0, inner.position.y + 11.0), Vector2(170.0, 32.0))
	var low_b: bool = (remaining_moves <= 1 and not solved)
	draw_rect(move_pill, Color("#2B1620") if low_b else Color("#162338"), true)
	draw_rect(move_pill, Color("#FB7185") if low_b else Color("#38BDF8"), false, 2.0)
	draw_string(font_bold, Vector2(move_pill.position.x, move_pill.position.y + 22.0), "⚡ 剩余步数: %d/%d" % [remaining_moves, max_moves], HORIZONTAL_ALIGNMENT_CENTER, move_pill.size.x, 14, Color("#FECDD3") if low_b else Color("#BAE6FD"))

	# Stage Arena
	var arena := Rect2(Vector2(inner.position.x + 24.0, inner.position.y + 58.0), Vector2(inner.size.x - 48.0, inner.size.y - 96.0))
	draw_rect(arena, Color("#0F1626"), true)
	draw_rect(arena, Color("#293957"), false, 2.0)

	var col_w := arena.size.x / 3.0
	var base_y := arena.end.y - 54.0
	var rod_top_y := arena.position.y + 62.0
	var rod_h := maxf(100.0, base_y - rod_top_y)
	var disk_h := clampf(floorf(rod_h / 6.2), 26.0, 42.0)
	var max_disk_w := clampf(col_w * 0.72, 110.0, 210.0)
	var min_disk_w := clampf(max_disk_w * 0.40, 52.0, 92.0)

	_peg_rects.clear()
	for p: int in [1, 2, 3]:
		var cx := floorf(arena.position.x + (float(p) - 0.5) * col_w)
		var zone := Rect2(Vector2(arena.position.x + float(p - 1) * col_w + 10.0, arena.position.y + 12.0), Vector2(col_w - 20.0, arena.size.y - 24.0))
		_peg_rects[p] = zone

		var is_sel: bool = (selected_peg == p)
		var is_hov: bool = (hover_peg == p)
		var legal_dst: bool = (selected_peg != 0 and _can_drop(selected_peg, p))
		var illegal_dst: bool = (selected_peg != 0 and selected_peg != p and not legal_dst)

		var z_bg := Color("#152036") if (is_sel or (is_hov and selected_peg == 0)) else Color("#121A2C")
		if legal_dst and is_hov:
			z_bg = Color("#132A24")
		elif illegal_dst and is_hov:
			z_bg = Color("#2A1520")
		var z_bd := Color("#38BDF8") if is_sel else (Color("#4ADE80") if legal_dst else (Color("#FB7185") if (illegal_dst and is_hov) else (Color("#A78BFA") if p == target_peg else Color("#24324F"))))

		draw_rect(zone, z_bg, true)
		draw_rect(zone, z_bd, false, 2.5 if (is_sel or p == target_peg) else 1.5)

		# Column Title
		draw_string(font_bold, Vector2(zone.position.x, zone.position.y + 26.0), str(PEG_TITLES[p]), HORIZONTAL_ALIGNMENT_CENTER, zone.size.x, 15, Color("#DDD6FE") if p == target_peg else Color("#CBD5E1"))
		if p == target_peg:
			draw_string(font_reg, Vector2(zone.position.x, zone.position.y + 44.0), "★ 目标归位柱", HORIZONTAL_ALIGNMENT_CENTER, zone.size.x, 12, Color("#A78BFA"))

		# Pedestal & Vertical Rod
		var ped_rect := Rect2(Vector2(cx - max_disk_w * 0.54, base_y), Vector2(max_disk_w * 1.08, 16.0))
		draw_rect(ped_rect, Color("#334155"), true)
		draw_rect(ped_rect, Color("#64748B"), false, 2.0)

		var rod_rect := Rect2(Vector2(cx - 7.0, rod_top_y), Vector2(14.0, base_y - rod_top_y))
		draw_rect(rod_rect, Color("#475569"), true)
		draw_rect(rod_rect, Color("#94A3B8"), false, 1.5)

		# Stack of Energy Rings (bottom-to-top)
		var stack: Array = pegs.get(p, [])
		for idx: int in range(stack.size()):
			var d_sz := int(stack[idx])
			var ratio := float(d_sz - 1) / float(maxi(1, num_disks - 1))
			var dw := floorf(lerpf(min_disk_w, max_disk_w, ratio))
			var lift := 14.0 if (is_sel and idx == stack.size() - 1) else 0.0
			if _anim_timer > 0.0 and _anim_to_peg == p and idx == stack.size() - 1:
				lift = 8.0 * (_anim_timer / 0.12)
			var dy := base_y - float(idx + 1) * (disk_h + 4.0) - lift
			var drect := Rect2(Vector2(floorf(cx - dw * 0.5), floorf(dy)), Vector2(dw, disk_h))

			var pal: Dictionary = DISK_PALETTE.get(d_sz, DISK_PALETTE[1])
			draw_rect(drect, pal["fill"], true)
			# 16-bit bevel highlight strip
			draw_rect(Rect2(drect.position + Vector2(3.0, 3.0), Vector2(drect.size.x - 6.0, 5.0)), pal["light"], true)
			draw_rect(drect, Color("#F8FAFC") if (is_sel and idx == stack.size() - 1) else pal["border"], false, 2.5)
			draw_string(font_bold, Vector2(drect.position.x, drect.position.y + disk_h * 0.5 + 6.0), "%d号环" % d_sz, HORIZONTAL_ALIGNMENT_CENTER, drect.size.x, 14, Color("#0F172A"))

	var footer_txt := "点击源柱提起柱顶圆环 → 再点击目标柱落下（仅允许小环压大环）"
	if selected_peg != 0:
		var top_d := int((pegs[selected_peg] as Array)[-1])
		footer_txt = "已提起 %d号柱顶【%d号环】 → 请点击绿色可落目标柱（再次点击原柱取消）" % [selected_peg, top_d]
	draw_string(font_reg, Vector2(inner.position.x, inner.end.y - 12.0), footer_txt, HORIZONTAL_ALIGNMENT_CENTER, inner.size.x, 13, Color("#94A3B8"))
