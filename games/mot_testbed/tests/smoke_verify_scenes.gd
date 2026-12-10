extends SceneTree
## Headless smoke verification for all 3 games (`sokoban`, `memory_match`, `switch_maze`) in `games/mot_testbed`.

var _shell: Control = null
var _phase: int = 0
var _elapsed: float = 0.0

func _init() -> void:
	print("[SMOKE-V3] Starting MiDot verification across Sokoban, 16-Card Memory Match, and Switch Maze ...")

func _process(delta: float) -> bool:
	_elapsed += delta

	if _phase == 0:
		if MotSceneRegistry.game_count() < 6:
			_fail("Expected 6 games in MotSceneRegistry")
			return true
		var mem_pair := MotSceneRegistry.find_by_scene_path("res://scenes/memory_match/memory_01_classic_16.tscn")
		if mem_pair != Vector2i(1, 0):
			_fail("find_by_scene_path failed for memory_01_classic_16.tscn, got " + str(mem_pair))
			return true
		var chest_pair := MotSceneRegistry.find_by_scene_path("res://scenes/treasure_chest/chest_01_golden_hall.tscn")
		if chest_pair != Vector2i(2, 0):
			_fail("find_by_scene_path failed for chest_01_golden_hall.tscn, got " + str(chest_pair))
			return true
		var mine_pair := MotSceneRegistry.find_by_scene_path("res://scenes/minesweeper/mine_01_outpost.tscn")
		if mine_pair != Vector2i(3, 0):
			_fail("find_by_scene_path failed for mine_01_outpost.tscn, got " + str(mine_pair))
			return true
		var cipher_pair := MotSceneRegistry.find_by_scene_path("res://scenes/rune_cipher/cipher_01_apprentice.tscn")
		if cipher_pair != Vector2i(4, 0):
			_fail("find_by_scene_path failed for cipher_01_apprentice.tscn, got " + str(cipher_pair))
			return true
		var gomoku_pair := MotSceneRegistry.find_by_scene_path("res://scenes/gomoku/gomoku_01_dojo.tscn")
		if gomoku_pair != Vector2i(5, 0):
			_fail("find_by_scene_path failed for gomoku_01_dojo.tscn, got " + str(gomoku_pair))
			return true
		var bj_pair := MotSceneRegistry.find_by_scene_path("res://scenes/blackjack/bj_01_classic_table.tscn")
		if bj_pair != Vector2i(6, 0):
			_fail("find_by_scene_path failed for bj_01_classic_table.tscn, got " + str(bj_pair))
			return true
		var ext_pair := MotSceneRegistry.find_by_scene_path("res://scenes/dungeon_extraction/extract_01_greedy_trap.tscn")
		if ext_pair != Vector2i(7, 0):
			_fail("find_by_scene_path failed for extract_01_greedy_trap.tscn, got " + str(ext_pair))
			return true
		var mer_pair := MotSceneRegistry.find_by_scene_path("res://scenes/pixel_merchant/merchant_01_startup.tscn")
		if mer_pair != Vector2i(8, 0):
			_fail("find_by_scene_path failed for merchant_01_startup.tscn, got " + str(mer_pair))
			return true
		var lo_pair := MotSceneRegistry.find_by_scene_path("res://scenes/lights_out/lights_01_triad.tscn")
		if lo_pair != Vector2i(9, 0):
			_fail("find_by_scene_path failed for lights_01_triad.tscn, got " + str(lo_pair))
			return true
		var hn_pair := MotSceneRegistry.find_by_scene_path("res://scenes/hanoi_tower/hanoi_01_three_rings.tscn")
		if hn_pair != Vector2i(10, 0):
			_fail("find_by_scene_path failed for hanoi_01_three_rings.tscn, got " + str(hn_pair))
			return true
		var c24_pair := MotSceneRegistry.find_by_scene_path("res://scenes/card_24/card24_01_classic.tscn")
		if c24_pair != Vector2i(11, 0):
			_fail("find_by_scene_path failed for card24_01_classic.tscn, got " + str(c24_pair))
			return true
		var nim_pair := MotSceneRegistry.find_by_scene_path("res://scenes/nim_stones/nim_01_normal_temple.tscn")
		if nim_pair != Vector2i(12, 0):
			_fail("find_by_scene_path failed for nim_01_normal_temple.tscn, got " + str(nim_pair))
			return true
		var jug_pair := MotSceneRegistry.find_by_scene_path("res://scenes/water_jugs/jugs_01_classic_5_3.tscn")
		if jug_pair != Vector2i(13, 0):
			_fail("find_by_scene_path failed for jugs_01_classic_5_3.tscn, got " + str(jug_pair))
			return true
		var c4_pair := MotSceneRegistry.find_by_scene_path("res://scenes/connect_four/c4_01_dojo.tscn")
		if c4_pair != Vector2i(14, 0):
			_fail("find_by_scene_path failed for c4_01_dojo.tscn, got " + str(c4_pair))
			return true
		var ae_pair := MotSceneRegistry.find_by_scene_path("res://scenes/arcane_expedition/expedition_01_frostfire_gate.tscn")
		if ae_pair != Vector2i(15, 0):
			_fail("find_by_scene_path failed for expedition_01_frostfire_gate.tscn, got " + str(ae_pair))
			return true
		var maze_pair := MotSceneRegistry.find_by_scene_path("res://scenes/switch_maze/maze_02_dual_gate.tscn")
		if maze_pair != Vector2i(16, 1):
			_fail("find_by_scene_path failed for maze_02_dual_gate.tscn, got " + str(maze_pair))
			return true

		var main_packed := load("res://main.tscn") as PackedScene
		_shell = main_packed.instantiate() as Control
		root.add_child(_shell)
		_phase = 1
		_elapsed = 0.0
		return false

	if _phase == 1:
		if bool(_shell.get("hub_connected")) or _elapsed >= 1.4:
			# Switch to Game 02 (`memory_match`)
			_shell._on_game_selected(1)
			_phase = 2
			_elapsed = 0.0
		return false

	if _phase == 2:
		if bool(_shell.get("hub_connected")) or _elapsed >= 1.4:
			var mem_sc = _shell.get("active_scene")
			if mem_sc == null or mem_sc.get_scene_id() != "memory_01_classic_16":
				_fail("Expected memory_01_classic_16")
				return true
			var snap0: Dictionary = mem_sc.snapshot_world()
			var leak0 := MotMemoryNLTestSuite.verify_zero_hidden_leak(snap0)
			if leak0 != "":
				_fail(leak0)
				return true
			# Flip card #1 (flame)
			var r1: Dictionary = mem_sc.effect_flip_card("player", mem_sc, {"card_number": 1}, "smoke-flip-1")
			if str(r1.get("state", "")) != "executing":
				_fail("Expected executing for card #1 flip")
				return true
			_phase = 3
			_elapsed = 0.0
		return false

	if _phase == 3:
		var mem_sc = _shell.get("active_scene")
		if not bool(mem_sc.get("step_busy")):
			# Now flip card #2 (star -> mismatch! Must hold briefly and then conceal BOTH #1 and #2 back to hidden!)
			var r2: Dictionary = mem_sc.effect_flip_card("player", mem_sc, {"card_number": 2}, "smoke-flip-2")
			if str(r2.get("state", "")) != "executing":
				_fail("Expected executing for card #2 flip")
				return true
			_phase = 4
			_elapsed = 0.0
		return false

	if _phase == 4:
		var mem_sc = _shell.get("active_scene")
		if not bool(mem_sc.get("step_busy")):
			var snap_after: Dictionary = mem_sc.snapshot_world()
			var leak_after := MotMemoryNLTestSuite.verify_zero_hidden_leak(snap_after)
			if leak_after != "":
				_fail(leak_after)
				return true
			var hidden_arr: Array = snap_after.get("flippable_hidden_card_numbers", [])
			if hidden_arr.size() != 16 or snap_after.get("currently_open_card") != null:
				_fail("Expected all 16 cards concealed back to hidden after mismatch, got: " + JSON.stringify(snap_after))
				return true
			print("[SMOKE-V3] Memory Match 16-card epistemic concealment verified: 16/16 hidden, 0 symbol leaks!")

			# Also verify zero-delay rapid human mouse clicking (1st, 2nd, 3rd, 4th, 5th, 6th flip without waiting for anims!)
			mem_sc._on_human_card_clicked(1) # 1st flip: #1 (flame)
			mem_sc._on_human_card_clicked(2) # 2nd flip (0ms later!): #2 (star -> mismatch hold)
			mem_sc._on_human_card_clicked(3) # 3rd flip (0ms later during mismatch!): must immediately hide #1,#2 and open #3 (gem)
			mem_sc._on_human_card_clicked(5) # 4th flip (0ms later!): #5 (moon -> mismatch hold)
			mem_sc._on_human_card_clicked(1) # 5th flip (0ms later!): hides #3,#5 and opens #1 (flame)
			mem_sc._on_human_card_clicked(4) # 6th flip (0ms later!): matches #1 + #4 (flame)!
			var snap_rapid: Dictionary = mem_sc.snapshot_world()
			if int(snap_rapid.get("matched_pairs", 0)) != 1 or int(snap_rapid.get("flips_count", 0)) != 8:
				_fail("Rapid back-to-back human clicks dropped a flip! got: " + JSON.stringify(snap_rapid))
				return true
			print("[SMOKE-V3] Rapid zero-delay 6-click human card flipping verified: 0 dropped clicks!")

			# Switch to Game 03 (`treasure_chest`) and verify closed chests leak 0 treasure info!
			_shell._on_game_selected(2)
			var chest_sc = _shell.get("active_scene")
			if chest_sc == null or chest_sc.get_scene_id() != "chest_01_golden_hall":
				_fail("Expected chest_01_golden_hall")
				return true
			var chest_snap0: Dictionary = chest_sc.snapshot_world()
			var chest_leak0 := MotChestNLTestSuite.verify_zero_chest_leak(chest_snap0)
			if chest_leak0 != "":
				_fail(chest_leak0)
				return true
			chest_sc.human_open_chest(2)
			var chest_snap1: Dictionary = chest_sc.snapshot_world()
			var chest_leak1 := MotChestNLTestSuite.verify_zero_chest_leak(chest_snap1)
			if chest_leak1 != "":
				_fail(chest_leak1)
				return true
			chest_sc.close_chests_for_next_round()
			var chest_snap2: Dictionary = chest_sc.snapshot_world()
			var chest_leak2 := MotChestNLTestSuite.verify_zero_chest_leak(chest_snap2)
			if chest_leak2 != "":
				_fail(chest_leak2)
				return true
			print("[SMOKE-V4] Treasure Chest 3-chest epistemic concealment verified: 0 treasure leaks when closed!")

			# Switch to Game 04 (`minesweeper`) and verify hidden/flagged cells leak 0 mine info!
			_shell._on_game_selected(3)
			var mine_sc = _shell.get("active_scene")
			if mine_sc == null or mine_sc.get_scene_id() != "mine_01_outpost":
				_fail("Expected mine_01_outpost")
				return true
			var mine_snap0: Dictionary = mine_sc.snapshot_world()
			var mine_leak0 := MotMinesweeperNLTestSuite.verify_zero_mine_leak(mine_snap0)
			if mine_leak0 != "":
				_fail(mine_leak0)
				return true
			mine_sc.human_toggle_flag(4, 1)
			mine_sc.human_reveal_cell(3, 3)
			var mine_snap1: Dictionary = mine_sc.snapshot_world()
			var mine_leak1 := MotMinesweeperNLTestSuite.verify_zero_mine_leak(mine_snap1)
			if mine_leak1 != "":
				_fail(mine_leak1)
				return true
			print("[SMOKE-V5] Pixel Minesweeper 5x5 epistemic concealment verified: 0 mine/clue leaks!")

			# Switch to Game 05 (`rune_cipher`) and verify secret code leaks 0 info!
			_shell._on_game_selected(4)
			var cipher_sc = _shell.get("active_scene")
			if cipher_sc == null or cipher_sc.get_scene_id() != "cipher_01_apprentice":
				_fail("Expected cipher_01_apprentice")
				return true
			var cipher_snap0: Dictionary = cipher_sc.snapshot_world()
			var cipher_leak0 := MotCipherNLTestSuite.verify_zero_cipher_leak(cipher_snap0, cipher_sc)
			if cipher_leak0 != "":
				_fail(cipher_leak0)
				return true
			cipher_sc.human_submit_guess(1, 2, 4)
			var cipher_snap1: Dictionary = cipher_sc.snapshot_world()
			var cipher_leak1 := MotCipherNLTestSuite.verify_zero_cipher_leak(cipher_snap1, cipher_sc)
			if cipher_leak1 != "":
				_fail(cipher_leak1)
				return true
			print("[SMOKE-V6] Rune Cipher 3-slot epistemic concealment verified: 0 secret-code leaks!")

			# Switch to Game 06 (`gomoku`) and verify 9x9 adversarial counter-move integrity!
			_shell._on_game_selected(5)
			var gk_sc = _shell.get("active_scene")
			if gk_sc == null or gk_sc.get_scene_id() != "gomoku_01_dojo":
				_fail("Expected gomoku_01_dojo")
				return true
			gk_sc.human_place_stone(5, 5)
			var gk_snap: Dictionary = gk_sc.snapshot_world()
			if int(gk_snap.get("total_stones", 0)) != 2:
				_fail("Expected 2 stones after Black opening + White counter-move, got: " + JSON.stringify(gk_snap))
				return true
			print("[SMOKE-V7] Pixel Gomoku 9x9 board & rival counter-move verified!")

			# Switch to Game 07 (`blackjack`) and verify strict concealment of dealer hole card & shoe!
			_shell._on_game_selected(6)
			var bj_sc = _shell.get("active_scene")
			if bj_sc == null or bj_sc.get_scene_id() != "bj_01_classic_table":
				_fail("Expected bj_01_classic_table")
				return true
			var bj_snap0: Dictionary = bj_sc.snapshot_world()
			var bj_leak0 := MotBlackjackNLTestSuite.verify_zero_blackjack_leak(bj_snap0, bj_sc)
			if bj_leak0 != "":
				_fail(bj_leak0)
				return true
			bj_sc.human_stand()
			var bj_snap1: Dictionary = bj_sc.snapshot_world()
			var bj_leak1 := MotBlackjackNLTestSuite.verify_zero_blackjack_leak(bj_snap1, bj_sc)
			if bj_leak1 != "":
				_fail(bj_leak1)
				return true
			print("[SMOKE-V8] Pixel Blackjack epistemic hole-card & shoe concealment verified!")

			# Switch to Game 08 (`dungeon_extraction`) and verify movement, pickup, and extraction!
			_shell._on_game_selected(7)
			var ext_sc = _shell.get("active_scene")
			if ext_sc == null or ext_sc.get_scene_id() != "extract_01_greedy_trap":
				_fail("Expected extract_01_greedy_trap")
				return true
			ext_sc.human_move("down")
			ext_sc.human_move("right")
			ext_sc.human_pickup()
			ext_sc.human_move("left")
			ext_sc.human_move("up")
			ext_sc.human_extract()
			if int(ext_sc.get("extracted_gold")) != 30:
				_fail("Expected extracted_gold=30, got " + str(ext_sc.get("extracted_gold")))
				return true
			print("[SMOKE-V9] Dungeon Extraction stamina routing & extraction verified!")

			# Switch to Game 09 (`pixel_merchant`) and verify buy -> travel -> sell arbitrage!
			_shell._on_game_selected(8)
			var mer_sc = _shell.get("active_scene")
			if mer_sc == null or mer_sc.get_scene_id() != "merchant_01_startup":
				_fail("Expected merchant_01_startup")
				return true
			mer_sc.human_buy("herbs", 5)
			mer_sc.human_travel(2)
			mer_sc.human_sell("herbs", 5)
			if int(mer_sc.get("gold")) != 130:
				_fail("Expected merchant gold=130 after 5 herbs arbitrage, got " + str(mer_sc.get("gold")))
				return true
			print("[SMOKE-V10] Pixel Merchant 4-town arbitrage & compounding verified!")

			# Switch to Game 10 (`lights_out`) and verify 2-step corner cross-toggle cancellation!
			_shell._on_game_selected(9)
			var lo_sc = _shell.get("active_scene")
			if lo_sc == null or lo_sc.get_scene_id() != "lights_01_triad":
				_fail("Expected lights_01_triad")
				return true
			lo_sc.human_toggle(1, 1)
			lo_sc.human_toggle(3, 3)
			if int(lo_sc.count_lit()) != 0 or int(lo_sc.get("flips_used")) != 2:
				_fail("Expected lights_01_triad extinguished in 2 flips, got lit=" + str(lo_sc.count_lit()))
				return true
			print("[SMOKE-V11] Pixel Lights Out orthogonal cross-flip F2 cancellation verified!")

			# Switch to Game 11 (`hanoi_tower`) and verify strict ordering & 7-move 3-disk solve!
			_shell._on_game_selected(10)
			var hn_sc = _shell.get("active_scene")
			if hn_sc == null or hn_sc.get_scene_id() != "hanoi_01_three_rings":
				_fail("Expected hanoi_01_three_rings")
				return true
			for mv: Array in [[1, 3], [1, 2], [3, 2], [1, 3], [2, 1], [2, 3], [1, 3]]:
				hn_sc.human_move_disk(int(mv[0]), int(mv[1]))
			if not bool(hn_sc.is_tower_solved()) or int(hn_sc.get("moves_used")) != 7:
				_fail("Expected hanoi_01_three_rings solved in 7 moves")
				return true
			print("[SMOKE-V12] Hanoi Tower 3-disk 7-move recursion verified!")

			# Switch to Game 12 (`card_24` -> `02 · 分数奇局` [3,3,8,8]) and verify exact rational 8 / (3 - 8/3) = 24!
			_shell._on_game_selected(11)
			_shell._on_subscene_selected(1)
			var c24_sc = _shell.get("active_scene")
			if c24_sc == null or c24_sc.get_scene_id() != "card24_02_fraction":
				_fail("Expected card24_02_fraction")
				return true
			c24_sc.human_combine(3, 1, "/") # slot 5 = 8/3
			c24_sc.human_combine(2, 5, "-") # slot 6 = 3 - 8/3 = 1/3
			c24_sc.human_combine(4, 6, "/") # slot 7 = 8 / (1/3) = 24
			if not bool(c24_sc.is_target_solved()):
				_fail("Expected exact rational 8 / (3 - 8/3) = 24 to solve card24_02_fraction!")
				return true
			print("[SMOKE-V13] 24-Point exact rational fraction synthesis 8/(3-8/3)=24 verified!")

			# Switch to Game 13 (`nim_stones`) and verify Bouton XOR guardian reply!
			_shell._on_game_selected(12)
			var nim_sc = _shell.get("active_scene")
			if nim_sc == null or nim_sc.get_scene_id() != "nim_01_normal_temple":
				_fail("Expected nim_01_normal_temple")
				return true
			nim_sc.human_take_stones(1, 2) # [3,4,5] -> [1,4,5] (XOR=0), Guardian takes 1 from largest pile 3 -> [1,4,4]
			if JSON.stringify(nim_sc.get("piles")) != "[1,4,4]":
				_fail("Expected piles=[1,4,4] after optimal Nim opening, got " + JSON.stringify(nim_sc.get("piles")))
				return true
			print("[SMOKE-V14] Nim Stones Bouton-optimal Guardian verified!")

			# Switch to Game 14 (`water_jugs`) and verify 6-step 5L&3L -> 4L!
			_shell._on_game_selected(13)
			var wj_sc = _shell.get("active_scene")
			if wj_sc == null or wj_sc.get_scene_id() != "jugs_01_classic_5_3":
				_fail("Expected jugs_01_classic_5_3")
				return true
			wj_sc.human_fill(1)
			wj_sc.human_pour(1, 2)
			wj_sc.human_empty(2)
			wj_sc.human_pour(1, 2)
			wj_sc.human_fill(1)
			wj_sc.human_pour(1, 2)
			if not bool(wj_sc.is_jugs_solved()) or int(wj_sc.get("vol_a")) != 4:
				_fail("Expected water_jugs vol_a=4 after 6 steps")
				return true
			print("[SMOKE-V15] Water Jugs 6-step conservation transfer verified!")

			# Switch to Game 15 (`connect_four`) and verify gravity landing & counter-drop!
			_shell._on_game_selected(14)
			var c4_sc = _shell.get("active_scene")
			if c4_sc == null or c4_sc.get_scene_id() != "c4_01_dojo":
				_fail("Expected c4_01_dojo")
				return true
			c4_sc.human_drop_disc(4)
			if int(c4_sc.get_landing_row(4)) < 2:
				_fail("Expected Connect Four col 4 height >= 1 after drop")
				return true
			print("[SMOKE-V16] Connect Four 7x6 gravity drop & rival reply verified!")

			# Switch to Game 16 (`arcane_expedition`) and verify 180-entry cold catalog + 0B hot leak + combat win!
			_shell._on_game_selected(15)
			var ae_sc = _shell.get("active_scene")
			if ae_sc == null or ae_sc.get_scene_id() != "expedition_01_frostfire_gate":
				_fail("Expected expedition_01_frostfire_gate")
				return true
			if int(ae_sc.total_cold_entries_count()) != 180:
				_fail("Expected 180 cold catalog entries, got " + str(ae_sc.total_cold_entries_count()))
				return true
			var ae_snap0: Dictionary = ae_sc.snapshot_world()
			var ae_leak := MotExpeditionNLTestSuite.verify_zero_cold_leak(ae_snap0)
			if ae_leak != "":
				_fail(ae_leak)
				return true
			ae_sc.human_withdraw("B-17")
			ae_sc.human_drink("pot_holy")
			ae_sc.human_advance()
			ae_sc.human_advance()
			ae_sc.human_advance()
			ae_sc.human_challenge()
			if not bool(ae_sc.get("boss_defeated")):
				_fail("Expected frostfire chimera defeated after holy potion + corridor advance")
				return true
			print("[SMOKE-V17] Arcane Expedition 180-entry Cold Catalog (0B hot leak) & boss hunt verified!")

			var sdk: G2AOriginSDK = _shell.get("sdk")
			if sdk != null:
				sdk.report_player_presence(false, 0)
			_phase = 5
			_elapsed = 0.0
		return false

	if _phase == 5 and _elapsed >= 0.30:
		if _shell.get("listener") != null:
			_shell.listener.stop_listener()
		print("MOT_TESTBED_THREE_GAMES_VERIFY_OK")
		quit(0)
		return true

	return false

func _fail(reason: String) -> void:
	printerr("MOT_TESTBED_VERIFY_FAIL: " + reason)
	quit(1)
