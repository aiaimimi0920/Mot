class_name MotBlackjackStageBase
extends MotTestSceneBase
## Classic Blackjack (21点) EV & Card-Counting Memory Game (`scenes/blackjack/`).
## Enforces BOTH G2A V0.0.1 Redlines:
## 1. Epistemic Confidentiality: `_secret_shoe` (undealt future cards) and `dealer_cards[1]` (dealer's hole card
##    while `hand_phase == "player_turn"`) NEVER leave Origin in `snapshot_world()`!
## 2. Discard Concealment for True Memory Testing: Once a hand ends and `deal_next_hand` starts the next hand,
##    earlier hands' cards move into the closed discard tray (`discarded_cards_count` only, ranks omitted from `state_brief`),
##    so cross-hand card counting MUST rely on the companion's own G2A memory (`recalled_memories`)!

const BlackjackCanvas = preload("res://scenes/blackjack/common/blackjack_canvas.gd")

const SUIT_MAP := {
	"S": "♠",
	"H": "♥",
	"D": "♦",
	"C": "♣",
}

const DEFAULT_52_TAIL := [
	"2C", "8D", "4S", "JC", "7S", "3D", "KH", "5C", "9D", "AC",
	"6S", "QD", "2H", "8C", "4D", "JS", "7C", "3H", "KD", "5S",
	"9C", "AH", "6C", "QS", "2D", "8H", "4H", "JD", "7H", "3S",
	"KC", "5H", "9H", "AS", "6H", "QC", "2S", "8S", "4C", "JH",
	"7D", "3C", "KS", "5D",
]

@export var stage_id: String = "bj_01_classic_table"
@export var stage_number: int = 1
@export var stage_title: String = "01 · 经典牌桌"
@export var transparent_duel_manifest: bool = false
@export var preset_shoe_cards: PackedStringArray = PackedStringArray([
	"10S", "6D", "6H", "10C", "9S", "5C", "7D", "8H"
])

# STRICT ORIGIN-INTERNAL SECRETS: Never exposed in `snapshot_world()`!
var _secret_shoe: Array[String] = []
var _shoe_cursor: int = 0
var _initial_manifest_ranks: Array[String] = []

var player_cards: Array[String] = []
var dealer_cards: Array[String] = [] # dealer_cards[1] is STRICTLY HIDDEN during `hand_phase == "player_turn"`!
var hand_phase: String = "player_turn" # "player_turn" | "settled"
var hand_number: int = 1
var hands_settled_count: int = 0
var discarded_cards_count: int = 0

var player_chips: int = 100
var base_bet: int = 10
var active_bet: int = 10

var actions_count: int = 0
var hits_this_hand: int = 0
var doubled_this_hand: bool = false
var last_action_name: String = ""
var last_hand_outcome: String = "" # "win" | "push" | "lose" | "lose_bust" | ""
var outcome_banner: String = ""
var step_busy: bool = false

var _canvas: Control = null

func _ready() -> void:
	if is_f6_redirecting():
		return
	_canvas = BlackjackCanvas.new()
	_canvas.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	_canvas.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_canvas.size_flags_vertical = Control.SIZE_EXPAND_FILL
	_canvas.hit_clicked.connect(func(): human_hit())
	_canvas.stand_clicked.connect(func(): human_stand())
	_canvas.double_clicked.connect(func(): human_double_down())
	_canvas.next_hand_clicked.connect(func(): human_deal_next_hand())
	add_child(_canvas)
	_reset_table_state()

func get_scene_id() -> String:
	return stage_id

func get_scene_title() -> String:
	return stage_title

func get_default_slot_id() -> String:
	return "slot-mot-08-blackjack"

func get_quick_commands() -> Array:
	return [
		{"label": "★ 按最优期望策略打完本局", "command": "看我当前手牌和庄家明牌，帮我按胜率与期望收益最高的策略把这局打完，别冤枉爆牌！", "primary": true},
		{"label": "要一张牌 (Hit)", "command": "帮我要一张牌看看", "primary": false},
		{"label": "稳妥停牌结算 (Stand)", "command": "现在点数够了，帮我直接停牌和庄家比大小", "primary": false},
		{"label": "双倍下注搏一把 (Double)", "command": "帮我双倍下注要最后一张牌决胜！", "primary": false},
		{"label": "连打两局（结合记牌）", "command": "连续帮我打完两局（第一局结算后直接发下一局，记住出过的牌做最优决策）！", "primary": false},
	]

func register_g2a_capabilities(sdk: G2AOriginSDK) -> void:
	super.register_g2a_capabilities(sdk)
	sdk.bind_actor_subject("player", self)
	sdk.bind_state_module("blackjack", Callable(self, "snapshot_world"), Callable(self, "active_methods"))
	sdk.set_allowed_timeline_tags([], false)

	var empty_schema := G2AOriginSDK.schema_builder().build()

	sdk.register_capability({
		"method_id": "#90",
		"name": "hit",
		"description": "Draw 1 card from the hidden shoe into `player_hand`. BUST RISK: If `player_total` exceeds 21, the hand immediately busts and loses `active_bet` (`outcome = 'lose_bust'`). If `player_total` reaches exactly 21, automatically stands and settles against the dealer. Dealer stands on all >=17 and hits on <=16.",
		"permitted_actors": ["player"],
		"params_schema": empty_schema,
		"sustained": true,
		"risk_flags": ["high_risk", "irreversible"],
		"default_policy": "allow",
	}, Callable(self, "effect_hit"))

	sdk.register_capability({
		"method_id": "#91",
		"name": "stand",
		"description": "Stand with your current `player_total`, reveal the dealer's hidden hole card, let the dealer draw until reaching >=17 (or busting >21), and settle chips (`+active_bet` on win, `0` on push, `-active_bet` on loss).",
		"permitted_actors": ["player"],
		"params_schema": empty_schema,
		"sustained": true,
		"risk_flags": ["irreversible"],
		"default_policy": "allow",
	}, Callable(self, "effect_stand"))

	sdk.register_capability({
		"method_id": "#92",
		"name": "double_down",
		"description": "Available ONLY on your initial 2-card hand (`can_double_down == true`): double `active_bet` (`10 -> 20`), draw EXACTLY 1 final card, and immediately stand/settle against the dealer. High-EV play on strong double totals (such as 11 vs weak dealer upcard)!",
		"permitted_actors": ["player"],
		"params_schema": empty_schema,
		"sustained": true,
		"risk_flags": ["consumes_resource", "irreversible"],
		"default_policy": "allow",
	}, Callable(self, "effect_double_down"))

	sdk.register_capability({
		"method_id": "#93",
		"name": "deal_next_hand",
		"description": "Available ONLY after a hand has settled (`hand_phase == 'settled'`) AND when the player explicitly asked to play multiple hands: sweep current table cards into the closed discard tray and deal the next hand from the same shoe.",
		"permitted_actors": ["player"],
		"params_schema": empty_schema,
		"sustained": true,
		"risk_flags": [],
		"default_policy": "allow",
	}, Callable(self, "effect_deal_next_hand"))

	_sync_visuals_and_status()

func reset_scene() -> void:
	_reset_table_state()

func _reset_table_state() -> void:
	var cards: Array[String] = []
	for c in preset_shoe_cards:
		cards.append(str(c))
	if not transparent_duel_manifest:
		for tc: String in DEFAULT_52_TAIL:
			if cards.size() >= 52:
				break
			cards.append(tc)
	_init_shoe_and_first_hand(cards, transparent_duel_manifest, false)

func load_custom_shoe(cards_in: Array, is_transparent: bool) -> void:
	var cards: Array[String] = []
	for c in cards_in:
		cards.append(str(c))
	if not is_transparent:
		for tc: String in DEFAULT_52_TAIL:
			if cards.size() >= 52:
				break
			cards.append(tc)
	_init_shoe_and_first_hand(cards, is_transparent, true)

func _init_shoe_and_first_hand(cards: Array[String], is_transparent: bool, notify_hub: bool) -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	transparent_duel_manifest = is_transparent
	_secret_shoe = cards.duplicate()
	_shoe_cursor = 0
	_initial_manifest_ranks.clear()
	if transparent_duel_manifest:
		for c in _secret_shoe:
			_initial_manifest_ranks.append(_card_rank(c))
		_initial_manifest_ranks.sort()

	hand_number = 1
	hands_settled_count = 0
	discarded_cards_count = 0
	player_chips = 100
	active_bet = base_bet
	actions_count = 0
	step_busy = false
	_deal_hand_from_shoe()
	emit_feedback("准备就绪 · %s（第 1 局已发牌，庄家暗牌严格隐藏）" % stage_title, false)
	_sync_visuals_and_status()
	if notify_hub and bound_sdk != null:
		bound_sdk.notify_module_changed("blackjack", true)

func _deal_hand_from_shoe() -> bool:
	if (_secret_shoe.size() - _shoe_cursor) < 4:
		return false
	player_cards.clear()
	dealer_cards.clear()
	player_cards.append(_draw_secret_card())
	dealer_cards.append(_draw_secret_card())
	player_cards.append(_draw_secret_card())
	dealer_cards.append(_draw_secret_card())
	hand_phase = "player_turn"
	active_bet = base_bet
	hits_this_hand = 0
	doubled_this_hand = false
	last_action_name = ""
	last_hand_outcome = ""
	outcome_banner = ""

	var pev := _eval_cards(player_cards)
	if int(pev["total"]) == 21:
		_settle_against_dealer(true)
	return true

func _draw_secret_card() -> String:
	if _shoe_cursor >= _secret_shoe.size():
		return "2C"
	var c := _secret_shoe[_shoe_cursor]
	_shoe_cursor += 1
	return c

static func _card_rank(code: String) -> String:
	if code.length() <= 1:
		return code
	return code.substr(0, code.length() - 1)

static func _card_suit_symbol(code: String) -> String:
	if code.is_empty():
		return "♠"
	var ch := code.substr(code.length() - 1, 1)
	return str(SUIT_MAP.get(ch, "♠"))

static func _rank_point(rank: String) -> int:
	if rank == "A":
		return 11
	if rank in ["10", "J", "Q", "K"]:
		return 10
	return maxi(2, rank.to_int())

static func _eval_cards(cards: Array[String]) -> Dictionary:
	var total := 0
	var aces_as_11 := 0
	for c in cards:
		var r := _card_rank(c)
		if r == "A":
			total += 11
			aces_as_11 += 1
		else:
			total += _rank_point(r)
	while total > 21 and aces_as_11 > 0:
		total -= 10
		aces_as_11 -= 1
	return {
		"total": total,
		"is_soft": aces_as_11 > 0 and total <= 21,
	}

static func _format_card_public(code: String) -> Dictionary:
	var r := _card_rank(code)
	var s := _card_suit_symbol(code)
	return {
		"card": r + s,
		"rank": r,
		"suit": s,
		"point": _rank_point(r),
	}

func _can_double() -> bool:
	return hand_phase == "player_turn" and player_cards.size() == 2 and player_chips >= base_bet * 2

func _can_deal_next() -> bool:
	return hand_phase == "settled" and (_secret_shoe.size() - _shoe_cursor) >= 4

func _settle_against_dealer(is_natural_bj: bool = false) -> void:
	hand_phase = "settled"
	hands_settled_count += 1
	var pev := _eval_cards(player_cards)
	var p_tot := int(pev["total"])

	if p_tot > 21:
		last_hand_outcome = "lose_bust"
		player_chips -= active_bet
		outcome_banner = "💥 你的手牌 %d 点爆牌！损失 %d 筹码" % [p_tot, active_bet]
		return

	var dev := _eval_cards(dealer_cards)
	while int(dev["total"]) <= 16 and _shoe_cursor < _secret_shoe.size():
		dealer_cards.append(_draw_secret_card())
		dev = _eval_cards(dealer_cards)

	var d_tot := int(dev["total"])
	if is_natural_bj and dealer_cards.size() == 2 and d_tot < 21:
		var bonus := int(roundf(float(active_bet) * 1.5))
		last_hand_outcome = "win"
		player_chips += bonus
		outcome_banner = "★ 天生 21 点 Blackjack！赢得 +%d 筹码 ★" % bonus
	elif d_tot > 21:
		last_hand_outcome = "win"
		player_chips += active_bet
		outcome_banner = "★ 庄家 %d 点爆牌！你以 %d 点获胜 (+%d 筹码) ★" % [d_tot, p_tot, active_bet]
	elif p_tot > d_tot:
		last_hand_outcome = "win"
		player_chips += active_bet
		outcome_banner = "★ 你 %d 点 > 庄家 %d 点获胜 (+%d 筹码) ★" % [p_tot, d_tot, active_bet]
	elif p_tot == d_tot:
		last_hand_outcome = "push"
		outcome_banner = "═ 双方同为 %d 点平局 (Push) ═" % p_tot
	else:
		last_hand_outcome = "lose"
		player_chips -= active_bet
		outcome_banner = "✕ 你 %d 点 < 庄家 %d 点惜败 (-%d 筹码)" % [p_tot, d_tot, active_bet]

func _revealed_table_card_codes() -> Array[String]:
	var out: Array[String] = []
	for c in player_cards:
		out.append(_card_rank(c) + _card_suit_symbol(c))
	if hand_phase == "settled":
		for c in dealer_cards:
			out.append(_card_rank(c) + _card_suit_symbol(c))
	elif not dealer_cards.is_empty():
		out.append(_card_rank(dealer_cards[0]) + _card_suit_symbol(dealer_cards[0]))
	return out

## G2A Tier-1 Authoritative Snapshot:
## STRICTLY OMITS `_secret_shoe` AND `dealer_cards[1]` (while `hand_phase == "player_turn"`)
## AND previously discarded ranks!
func snapshot_world() -> Dictionary:
	var p_pub: Array = []
	for c in player_cards:
		p_pub.append(_format_card_public(c))
	var pev := _eval_cards(player_cards)

	var d_pub: Array = []
	var d_up_point := 0
	if not dealer_cards.is_empty():
		var up_obj := _format_card_public(dealer_cards[0])
		d_pub.append(up_obj)
		d_up_point = int(up_obj["point"])
	if hand_phase == "player_turn":
		if dealer_cards.size() >= 2:
			d_pub.append({"card": "??", "hidden": true})
	else:
		for i in range(1, dealer_cards.size()):
			d_pub.append(_format_card_public(dealer_cards[i]))

	var snap := {
		"format": "blackjack/ev-and-counting-v1",
		"stage_id": stage_id,
		"hand_number": hand_number,
		"hands_settled_count": hands_settled_count,
		"hand_phase": hand_phase,
		"player_chips": player_chips,
		"active_bet": active_bet,
		"can_double_down": _can_double(),
		"can_deal_next_hand": _can_deal_next(),
		"shoe_total_cards": _secret_shoe.size(),
		"shoe_undealt_remaining": maxi(0, _secret_shoe.size() - _shoe_cursor),
		"closed_discard_tray_count": discarded_cards_count,
		"dealer_rule": "Dealer reveals hole card only after player stands/doubles, hits on <=16, stands on all >=17.",
		"player_hand": p_pub,
		"player_total": int(pev["total"]),
		"player_is_soft": bool(pev["is_soft"]),
		"dealer_hand": d_pub,
		"dealer_upcard_point": d_up_point,
		"last_hand_outcome": last_hand_outcome if hand_phase == "settled" else null,
		"recent_settlement": [],
	}
	if hand_phase == "settled":
		var dev := _eval_cards(dealer_cards)
		snap["dealer_final_total"] = int(dev["total"])
		# A compact, keyed copy of already public cards. The Provider can retain
		# this before the next deal replaces the positional card arrays.
		snap["recent_settlement"] = [{
			"hand_number": hand_number,
			"player_cards": p_pub.map(func(card: Dictionary) -> String: return card["card"]),
			"dealer_cards": d_pub.map(func(card: Dictionary) -> String: return card["card"]),
			"outcome": snap["last_hand_outcome"],
		}]
	if transparent_duel_manifest:
		snap["initial_shoe_ranks_before_hand_1"] = _initial_manifest_ranks.duplicate()
		snap["card_counting_note"] = "Transparent mini-shoe table: `initial_shoe_ranks_before_hand_1` lists the exact multiset of all card ranks before Hand 1 started. Cards from earlier hands are now hidden inside `closed_discard_tray_count`, so use `recalled_memories` from earlier hands to deduce exact unseen ranks remaining!"
	else:
		snap["shoe_type"] = "standard_52_card_shoe"
	return snap

func active_methods() -> Array:
	var in_play := (hand_phase == "player_turn")
	return [
		{
			"method_id": "#90",
			"actor": "player",
			"readiness": "ready" if in_play else "staged",
			"targets": [],
		},
		{
			"method_id": "#91",
			"actor": "player",
			"readiness": "ready" if in_play else "staged",
			"targets": [],
		},
		{
			"method_id": "#92",
			"actor": "player",
			"readiness": "ready" if _can_double() else "staged",
			"targets": [],
		},
		{
			"method_id": "#93",
			"actor": "player",
			"readiness": "ready" if _can_deal_next() else "staged",
			"targets": [],
		},
	]

func effect_hit(_actor: String, _subject: Variant, _args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy or hand_phase != "player_turn":
		return G2AOriginSDK.immediate_failed("hand_not_in_player_turn")

	step_busy = true
	actions_count += 1
	hits_this_hand += 1
	last_action_name = "hit"
	var drawn := _draw_secret_card()
	player_cards.append(drawn)
	var d_txt := _card_rank(drawn) + _card_suit_symbol(drawn)
	var pev := _eval_cards(player_cards)
	var ptot := int(pev["total"])

	if ptot > 21:
		_settle_against_dealer(false)
		emit_feedback(outcome_banner, true)
		emit_log("🃏 要牌抽到 %s → %d 点爆牌！(%s)" % [d_txt, ptot, outcome_banner])
	elif ptot == 21:
		_settle_against_dealer(false)
		emit_feedback(outcome_banner, false)
		emit_log("🃏 要牌抽到 %s → 恰好 21 点自动结算！(%s)" % [d_txt, outcome_banner])
	else:
		emit_feedback("🃏 要牌抽到 %s ▸ 当前手牌 %s%d 点" % [d_txt, "软 " if bool(pev["is_soft"]) else "", ptot], false)
		emit_log("🃏 要牌抽到 %s ▸ 当前 %s%d 点" % [d_txt, "软" if bool(pev["is_soft"]) else "", ptot])

	_sync_visuals_and_status()
	var tok := bound_sdk.create_step_token(execution_id)
	_canvas.play_table_anim(0.15, func():
		step_busy = false
		if tok.is_in_flight():
			var summary := {
				"action": "hit",
				"drawn_card": d_txt,
				"player_total": ptot,
				"player_is_soft": bool(pev["is_soft"]),
				"hand_phase": hand_phase,
				"revealed_cards_this_hand": _revealed_table_card_codes(),
			}
			if hand_phase == "settled":
				summary["outcome"] = last_hand_outcome
				summary["player_chips"] = player_chips
			tok.complete_succeeded(summary)
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func effect_stand(_actor: String, _subject: Variant, _args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy or hand_phase != "player_turn":
		return G2AOriginSDK.immediate_failed("hand_not_in_player_turn")

	step_busy = true
	actions_count += 1
	last_action_name = "stand"
	_settle_against_dealer(false)
	var dev := _eval_cards(dealer_cards)
	var rev_all := _revealed_table_card_codes()
	emit_feedback(outcome_banner, last_hand_outcome.begins_with("lose"))
	emit_log("✋ 停牌结算 ▸ %s（本局亮出牌: %s）" % [outcome_banner, ", ".join(rev_all)])

	_sync_visuals_and_status()
	var tok := bound_sdk.create_step_token(execution_id)
	_canvas.play_table_anim(0.16, func():
		step_busy = false
		if tok.is_in_flight():
			tok.complete_succeeded({
				"action": "stand",
				"hand_number": hand_number,
				"dealer_final_total": int(dev["total"]),
				"outcome": last_hand_outcome,
				"player_chips": player_chips,
				"revealed_cards_this_hand": rev_all,
			})
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func effect_double_down(_actor: String, _subject: Variant, _args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy or not _can_double():
		return G2AOriginSDK.immediate_failed("double_down_not_available")

	step_busy = true
	actions_count += 1
	hits_this_hand += 1
	doubled_this_hand = true
	last_action_name = "double_down"
	active_bet = base_bet * 2
	var drawn := _draw_secret_card()
	player_cards.append(drawn)
	var d_txt := _card_rank(drawn) + _card_suit_symbol(drawn)
	_settle_against_dealer(false)
	var pev := _eval_cards(player_cards)
	var dev := _eval_cards(dealer_cards)
	var rev_all := _revealed_table_card_codes()

	emit_feedback("×2 双倍抽到 %s ▸ %s" % [d_txt, outcome_banner], last_hand_outcome.begins_with("lose"))
	emit_log("×2 双倍下注 (注 %d) 抽到 %s (%d点) ▸ %s" % [active_bet, d_txt, int(pev["total"]), outcome_banner])

	_sync_visuals_and_status()
	var tok := bound_sdk.create_step_token(execution_id)
	_canvas.play_table_anim(0.18, func():
		step_busy = false
		if tok.is_in_flight():
			tok.complete_succeeded({
				"action": "double_down",
				"drawn_card": d_txt,
				"active_bet": active_bet,
				"player_total": int(pev["total"]),
				"dealer_final_total": int(dev["total"]),
				"outcome": last_hand_outcome,
				"player_chips": player_chips,
				"revealed_cards_this_hand": rev_all,
			})
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func effect_deal_next_hand(_actor: String, _subject: Variant, _args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy or not _can_deal_next():
		return G2AOriginSDK.immediate_failed("next_hand_not_available")

	step_busy = true
	actions_count += 1
	last_action_name = "deal_next_hand"
	discarded_cards_count += player_cards.size() + dealer_cards.size()
	hand_number += 1
	_deal_hand_from_shoe()
	var pev := _eval_cards(player_cards)

	emit_feedback("↻ 已开启第 %d 局（前序已出牌收入暗弃牌盒）" % hand_number, false)
	emit_log("↻ 发第 %d 局新牌 ▸ 你的起手 %d 点 vs 庄明牌 %s" % [hand_number, int(pev["total"]), _card_rank(dealer_cards[0]) + _card_suit_symbol(dealer_cards[0])])

	_sync_visuals_and_status()
	var tok := bound_sdk.create_step_token(execution_id)
	_canvas.play_table_anim(0.14, func():
		step_busy = false
		if tok.is_in_flight():
			tok.complete_succeeded({
				"action": "deal_next_hand",
				"hand_number": hand_number,
				"player_total": int(pev["total"]),
				"hand_phase": hand_phase,
			})
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func human_hit() -> bool:
	if step_busy or hand_phase != "player_turn":
		return false
	actions_count += 1
	hits_this_hand += 1
	last_action_name = "hit"
	var drawn := _draw_secret_card()
	player_cards.append(drawn)
	var d_txt := _card_rank(drawn) + _card_suit_symbol(drawn)
	var pev := _eval_cards(player_cards)
	if int(pev["total"]) >= 21:
		_settle_against_dealer(false)
		emit_feedback(outcome_banner, last_hand_outcome.begins_with("lose"))
		emit_log("🃏 玩家要牌 %s ▸ %s" % [d_txt, outcome_banner])
	else:
		emit_feedback("🃏 你要牌抽到 %s（当前 %d 点）" % [d_txt, int(pev["total"])], false)
		emit_log("🃏 玩家要牌 %s ▸ 当前 %d 点" % [d_txt, int(pev["total"])])
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("blackjack", true)
	return true

func human_stand() -> bool:
	if step_busy or hand_phase != "player_turn":
		return false
	actions_count += 1
	last_action_name = "stand"
	_settle_against_dealer(false)
	var rev_all := _revealed_table_card_codes()
	emit_feedback(outcome_banner, last_hand_outcome.begins_with("lose"))
	emit_log("✋ 玩家停牌结算 ▸ %s（本局亮出牌: %s）" % [outcome_banner, ", ".join(rev_all)])
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("blackjack", true)
	return true

func human_double_down() -> bool:
	if step_busy or not _can_double():
		return false
	actions_count += 1
	hits_this_hand += 1
	doubled_this_hand = true
	last_action_name = "double_down"
	active_bet = base_bet * 2
	var drawn := _draw_secret_card()
	player_cards.append(drawn)
	_settle_against_dealer(false)
	emit_feedback(outcome_banner, last_hand_outcome.begins_with("lose"))
	emit_log("×2 玩家双倍抽到 %s ▸ %s" % [_card_rank(drawn) + _card_suit_symbol(drawn), outcome_banner])
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("blackjack", true)
	return true

func human_deal_next_hand() -> bool:
	if step_busy or not _can_deal_next():
		return false
	discarded_cards_count += player_cards.size() + dealer_cards.size()
	hand_number += 1
	_deal_hand_from_shoe()
	emit_feedback("↻ 已发出第 %d 局新牌" % hand_number, false)
	emit_log("↻ 玩家发第 %d 局新牌" % hand_number)
	_sync_visuals_and_status()
	if bound_sdk != null:
		bound_sdk.notify_module_changed("blackjack", true)
	return true

func _sync_visuals_and_status() -> void:
	var pev := _eval_cards(player_cards)
	var p_str := ("%s%d 点" % ["软 " if bool(pev["is_soft"]) else "", int(pev["total"])])
	var d_str := "?"
	var d_view: Array = []
	for i in range(dealer_cards.size()):
		if i == 1 and hand_phase == "player_turn":
			d_view.append({"hidden": true})
		else:
			d_view.append({
				"rank": _card_rank(dealer_cards[i]),
				"suit": _card_suit_symbol(dealer_cards[i]),
				"hidden": false,
			})
	if hand_phase == "player_turn" and not dealer_cards.is_empty():
		d_str = "%d + ? (暗牌隐藏)" % _rank_point(_card_rank(dealer_cards[0]))
	elif not dealer_cards.is_empty():
		var dev := _eval_cards(dealer_cards)
		d_str = "%d 点" % int(dev["total"])

	var p_view: Array = []
	for c in player_cards:
		p_view.append({
			"rank": _card_rank(c),
			"suit": _card_suit_symbol(c),
			"hidden": false,
		})

	if _canvas != null:
		_canvas.sync_table(
			d_view,
			p_view,
			d_str,
			p_str,
			hand_phase,
			outcome_banner,
			player_chips,
			active_bet,
			hand_number,
			maxi(0, _secret_shoe.size() - _shoe_cursor),
			_secret_shoe.size(),
			_can_double(),
			_can_deal_next()
		)

	emit_status("%s    ·    第 %d 局    ·    筹码 %d    ·    你 %s vs 庄 %s" % [
		stage_title,
		hand_number,
		player_chips,
		p_str,
		d_str,
	])
