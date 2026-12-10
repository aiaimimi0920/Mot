extends SceneTree
## Drive normal public game actions without accessing the shoe or secret code.

const Blackjack = preload("res://scenes/blackjack/common/blackjack_stage_base.gd")
const Cipher = preload("res://scenes/rune_cipher/common/rune_cipher_stage_base.gd")

func _initialize() -> void:
	call_deferred("_capture")

func _capture() -> void:
	var args := OS.get_cmdline_user_args()
	if args.size() != 1:
		_fail("Expected one output JSON path")
		return
	var host := Control.new()
	root.add_child(host)
	var classic := _table(host, "bj_01_classic_table", 2)
	var short_shoe := _table(host, "bj_02_high_count_shoe", 1)
	var cipher := _cipher(host)
	if classic.is_empty() or short_shoe.is_empty() or cipher.is_empty():
		_fail("Public action sequence failed")
		return
	var output := FileAccess.open(args[0], FileAccess.WRITE)
	if output == null:
		_fail("Cannot open capture: %s" % error_string(FileAccess.get_open_error()))
		return
	output.store_line(JSON.stringify({"classic": classic, "short_shoe": short_shoe, "cipher": cipher}))
	output.close()
	host.free()
	print("DEDUCTION_MEMORY_CAPTURE blackjack_frames=%d cipher_frames=%d" % [
		classic["frames"].size() + short_shoe["frames"].size(), cipher["frames"].size(),
	])
	quit(0)

func _table(host: Control, scene: String, hands: int) -> Dictionary:
	var path := "res://scenes/blackjack/%s.tscn" % scene
	var stage := (load(path) as PackedScene).instantiate() as Blackjack
	host.add_child(stage)
	var frames: Array[Dictionary] = [stage.snapshot_world()]
	for i in range(hands):
		if not stage.human_stand():
			return {}
		frames.append(stage.snapshot_world())
		if not stage.human_deal_next_hand():
			return {}
		frames.append(stage.snapshot_world())
	stage.reset_scene()
	var reset := stage.snapshot_world()
	stage.free()
	return {"frames": frames, "reset": reset}

func _cipher(host: Control) -> Dictionary:
	var path := "res://scenes/rune_cipher/cipher_03_grandmaster.tscn"
	var stage := (load(path) as PackedScene).instantiate() as Cipher
	host.add_child(stage)
	var frames: Array[Dictionary] = [stage.snapshot_world()]
	for guess in [[1, 2, 3], [4, 5, 6], [1, 4, 5], [5, 1, 4]]:
		if not stage.human_submit_guess(guess[0], guess[1], guess[2]):
			return {}
		frames.append(stage.snapshot_world())
	stage.reset_scene()
	var reset := stage.snapshot_world()
	stage.free()
	return {"frames": frames, "reset": reset}

func _fail(message: String) -> void:
	printerr("DEDUCTION_MEMORY_CAPTURE: " + message)
	quit(1)
