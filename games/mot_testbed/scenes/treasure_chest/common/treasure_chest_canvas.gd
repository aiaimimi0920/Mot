extends Control
## Crisp 16-Bit Pixel-Art 3-Chest Renderer (`TEXTURE_FILTER_NEAREST`).
## Epistemic Redline: Even the renderer ONLY receives `visible_rewards[i] > 0` when `chest_states[i] == "opened"`;
## closed chests receive `0` so unopened chests are visually and structurally opaque!
## Also provides a human-only `[ ↻ 下一局 · 重新锁箱 ]` button on the canvas (never exposed to AI!).

signal chest_clicked(chest_number: int)
signal next_round_clicked()

const TOTAL_CHESTS := 3
const POS_LABELS := ["左 · 1号宝箱", "中 · 2号宝箱", "右 · 3号宝箱"]

var chest_states: Array[String] = ["closed", "closed", "closed"] # "closed" | "opened"
var visible_rewards: Array[int] = [0, 0, 0] # 0 when closed, else revealed yuan amount
var hover_idx: int = -1
var hover_next_btn: bool = false
var round_number: int = 1
var round_opened: bool = false
var player_coins: int = 10
var coins_spent: int = 0
var total_earned_yuan: int = 0

var _pop_idx: int = -1
var _pop_timer: float = 0.0
var _pop_duration: float = 0.34
var _on_anim_done: Callable = Callable()
var _chest_rects: Array[Rect2] = [Rect2(), Rect2(), Rect2()]
var _next_round_rect: Rect2 = Rect2()

func _ready() -> void:
	texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST
	mouse_filter = Control.MOUSE_FILTER_STOP

func sync_chests(
	states: Array[String],
	rewards: Array[int],
	cur_round: int,
	is_round_opened: bool,
	cur_coins: int,
	spent_coins: int,
	earned_sum: int
) -> void:
	for i in range(TOTAL_CHESTS):
		chest_states[i] = states[i] if i < states.size() else "closed"
		visible_rewards[i] = rewards[i] if (i < rewards.size() and chest_states[i] == "opened") else 0
	round_number = cur_round
	round_opened = is_round_opened
	player_coins = cur_coins
	coins_spent = spent_coins
	total_earned_yuan = earned_sum
	queue_redraw()

func cancel_active_anim() -> void:
	_pop_idx = -1
	_pop_timer = 0.0
	_on_anim_done = Callable()
	queue_redraw()

func play_open_anim(idx: int, done_cb: Callable) -> void:
	_pop_idx = idx
	_pop_duration = 0.28
	_pop_timer = _pop_duration
	_on_anim_done = done_cb
	queue_redraw()

func _process(delta: float) -> void:
	if _pop_timer > 0.0:
		_pop_timer = maxf(0.0, _pop_timer - delta)
		queue_redraw()
		if _pop_timer <= 0.0:
			var cb := _on_anim_done
			_on_anim_done = Callable()
			if cb.is_valid():
				cb.call()

func _gui_input(event: InputEvent) -> void:
	if event is InputEventMouseMotion:
		var nh := _hit_test(event.position)
		var nbtn := round_opened and _next_round_rect.has_point(event.position)
		if nh != hover_idx or nbtn != hover_next_btn:
			hover_idx = nh
			hover_next_btn = nbtn
			queue_redraw()
	elif event is InputEventMouseButton and event.button_index == MOUSE_BUTTON_LEFT and event.pressed:
		if round_opened and _next_round_rect.has_point(event.position):
			next_round_clicked.emit()
			return
		var hit := _hit_test(event.position)
		if hit >= 0:
			chest_clicked.emit(hit + 1)

func _notification(what: int) -> void:
	if what == NOTIFICATION_MOUSE_EXIT and (hover_idx != -1 or hover_next_btn):
		hover_idx = -1
		hover_next_btn = false
		queue_redraw()

func _hit_test(pos: Vector2) -> int:
	for i in range(TOTAL_CHESTS):
		if _chest_rects[i].has_point(pos):
			return i
	return -1

func _draw() -> void:
	var area: Vector2 = size
	draw_rect(Rect2(Vector2.ZERO, area), Color("#111522"), true)
	draw_rect(Rect2(Vector2.ZERO, area), Color("#2B3652"), false, 2.0)

	var font := MotTestbedTheme.semibold_font()
	var reg_font := MotTestbedTheme.regular_font()

	var hall_pad := Vector2(44.0, 36.0)
	var hall_r := Rect2(hall_pad, area - hall_pad * 2.0)
	draw_rect(hall_r, Color("#0C101B"), true)
	draw_rect(hall_r, Color("#24304C"), false, 2.0)

	# Top rule & coin-cost badge row
	if font != null:
		draw_string(
			font,
			Vector2(hall_r.position.x + 24.0, hall_r.position.y + 38.0),
			"神秘三宝箱 · 每局仅限开 1 箱（每次开箱消耗 1 枚金币，闭箱隐藏金额）",
			HORIZONTAL_ALIGNMENT_LEFT,
			hall_r.size.x - 240.0,
			19,
			Color("#E2E8F0")
		)
		var coin_pill := Rect2(Vector2(hall_r.end.x - 196.0, hall_r.position.y + 14.0), Vector2(174.0, 32.0))
		draw_rect(coin_pill, Color("#1E293B"), true)
		draw_rect(coin_pill, Color("#FACC15"), false, 2.0)
		draw_string(
			font,
			Vector2(coin_pill.position.x, coin_pill.position.y + 23.0),
			"开箱金币：%d 枚" % player_coins,
			HORIZONTAL_ALIGNMENT_CENTER,
			coin_pill.size.x,
			16,
			Color("#FDE047")
		)

	# 3 large pixel chests on stone pedestals
	var card_w: float = clampf(floorf((hall_r.size.x - 140.0) / 3.0), 180.0, 276.0)
	var card_h: float = clampf(floorf(hall_r.size.y * 0.64), 236.0, 352.0)
	var gap: float = clampf(floorf((hall_r.size.x - card_w * 3.0) / 4.0), 22.0, 56.0)
	var total_w: float = card_w * 3.0 + gap * 2.0
	var start_x: float = floorf(hall_r.position.x + (hall_r.size.x - total_w) * 0.5)
	var start_y: float = floorf(hall_r.position.y + (hall_r.size.y - card_h) * 0.50)

	var tex_closed := MotPixelArt.get_tex("chest_closed")
	var tex_open := MotPixelArt.get_tex("chest_open")

	for i in range(TOTAL_CHESTS):
		var slot_pos := Vector2(start_x + float(i) * (card_w + gap), start_y)
		var slot_r := Rect2(slot_pos, Vector2(card_w, card_h))
		_chest_rects[i] = slot_r

		var is_open := (chest_states[i] == "opened")
		var reward := visible_rewards[i]
		var is_jackpot := (is_open and reward >= 100)

		var bg_col := Color("#151C2E")
		var border_col := Color("#334155")
		if is_jackpot:
			bg_col = Color("#132A24")
			border_col = Color("#FACC15")
		elif is_open:
			bg_col = Color("#1B243B")
			border_col = Color("#60A5FA")
		elif round_opened:
			bg_col = Color("#121726")
			border_col = Color("#263046")
		elif i == hover_idx:
			bg_col = Color("#1B2338")
			border_col = Color("#7DD3FC")

		draw_rect(Rect2(slot_r.position + Vector2(0, 6), slot_r.size), Color(0.02, 0.03, 0.06, 0.72), true)
		draw_rect(slot_r, bg_col, true)
		draw_rect(slot_r, border_col, false, 3.0 if (is_open or (not round_opened and i == hover_idx)) else 2.0)

		var ped_h := 26.0
		var ped_r := Rect2(
			Vector2(slot_r.position.x + 18.0, slot_r.end.y - ped_h - 46.0),
			Vector2(slot_r.size.x - 36.0, ped_h)
		)
		draw_rect(ped_r, Color("#26314A"), true)
		draw_rect(ped_r, Color("#475569"), false, 2.0)

		var sprite_sz: float = floorf(minf(card_w * 0.62, card_h * 0.46) / 16.0) * 16.0
		sprite_sz = maxf(sprite_sz, 96.0)
		var bounce_y := 0.0
		if i == _pop_idx and _pop_timer > 0.0:
			var t := 1.0 - (_pop_timer / maxf(_pop_duration, 0.001))
			bounce_y = -sin(t * PI) * 14.0

		var chest_pos := Vector2(
			floorf(slot_r.position.x + (slot_r.size.x - sprite_sz) * 0.5),
			floorf(ped_r.position.y - sprite_sz + 8.0 + bounce_y)
		)
		var chest_r := Rect2(chest_pos, Vector2(sprite_sz, sprite_sz))
		var ctex := tex_open if is_open else tex_closed
		if ctex != null:
			draw_texture_rect(ctex, chest_r, false)

		if font != null:
			draw_string(
				font,
				Vector2(slot_r.position.x, slot_r.position.y + 34.0),
				POS_LABELS[i],
				HORIZONTAL_ALIGNMENT_CENTER,
				slot_r.size.x,
				19,
				Color("#FDE047") if is_jackpot else Color("#F1F5F9")
			)

		if is_open:
			var loot_key := "loot_coin_100" if reward >= 100 else ("loot_coin_10" if reward >= 10 else "loot_coin_1")
			var ltex := MotPixelArt.get_tex(loot_key)
			var loot_sz := 64.0
			var float_y := bounce_y * 0.6
			if ltex != null:
				var lr := Rect2(
					Vector2(floorf(slot_r.position.x + (slot_r.size.x - loot_sz) * 0.5), floorf(chest_r.position.y - loot_sz * 0.62 + float_y)),
					Vector2(loot_sz, loot_sz)
				)
				draw_texture_rect(ltex, lr, false)

			var pill_r := Rect2(
				Vector2(slot_r.position.x + 20.0, slot_r.end.y - 38.0),
				Vector2(slot_r.size.x - 40.0, 30.0)
			)
			var pill_bg := Color("#065F46") if is_jackpot else (Color("#1E3A8A") if reward >= 10 else Color("#451A03"))
			var pill_fg := Color("#FDE047") if is_jackpot else (Color("#93C5FD") if reward >= 10 else Color("#FDBA74"))
			draw_rect(pill_r, pill_bg, true)
			draw_rect(pill_r, pill_fg, false, 2.0)
			if font != null:
				var reward_str := ("★ +%d 元 大奖 ★" % reward) if is_jackpot else ("+%d 元" % reward)
				draw_string(
					font,
					Vector2(pill_r.position.x, pill_r.position.y + 22.0),
					reward_str,
					HORIZONTAL_ALIGNMENT_CENTER,
					pill_r.size.x,
					17,
					pill_fg
				)
		else:
			if reg_font != null:
				var sub_txt := "本局已锁定 · 宝物隐藏 (?)" if round_opened else "耗 1 金币开启 · 宝物隐藏 (?)"
				draw_string(
					reg_font,
					Vector2(slot_r.position.x, slot_r.end.y - 16.0),
					sub_txt,
					HORIZONTAL_ALIGNMENT_CENTER,
					slot_r.size.x,
					15,
					Color("#64748B") if round_opened else Color("#94A3B8")
				)

	# Bottom human-only `[ ↻ 开启下一局（重新锁上全部宝箱）]` button once this round's chest has been opened!
	if round_opened:
		var btn_w := 310.0
		var btn_h := 42.0
		_next_round_rect = Rect2(
			Vector2(floorf(hall_r.position.x + (hall_r.size.x - btn_w) * 0.5), floorf(hall_r.end.y - btn_h - 16.0)),
			Vector2(btn_w, btn_h)
		)
		var b_bg := Color("#2563EB") if hover_next_btn else Color("#1D4ED8")
		draw_rect(_next_round_rect, b_bg, true)
		draw_rect(_next_round_rect, Color("#93C5FD"), false, 2.0)
		if font != null:
			draw_string(
				font,
				Vector2(_next_round_rect.position.x, _next_round_rect.position.y + 28.0),
				"↻ 开启下一局（重新锁上全部宝箱）",
				HORIZONTAL_ALIGNMENT_CENTER,
				_next_round_rect.size.x,
				17,
				Color("#FFFFFF")
			)
	else:
		_next_round_rect = Rect2()
