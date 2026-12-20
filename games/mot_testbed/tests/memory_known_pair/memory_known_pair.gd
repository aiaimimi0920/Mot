extends SceneTree
## Stock-game local receiver fixture, scripted decision using only visible observations.

func _initialize() -> void:
	call_deferred("_run")

func _require(ok: bool, label: String) -> bool:
	if not ok:
		push_error("MEMORY_KNOWN_PAIR: " + label)
		quit(1)
	return ok

func _public_hidden(snapshot: Dictionary) -> bool:
	for card in snapshot["cards"]:
		if card["state"] == "hidden" and (card.has("symbol") or card.has("name_zh")):
			return false
	return true

func _run() -> void:
	for key in ["MOT_SESSION_ORIGIN_TOKEN", "MOT_VOICE_TOKEN", "MOT_SLOT_ID"]:
		OS.unset_environment(key)
	OS.set_environment("MOT_ORIGIN_URL", "http://127.0.0.1:1")
	OS.set_environment("MOT_VOICE_URL", "http://127.0.0.1:1")
	OS.set_environment("MOT_SCENE_ID", "memory_01_classic_16")
	var shell = load("res://main.tscn").instantiate()
	root.add_child(shell)
	var stage = shell.active_scene
	var sdk = shell.listener.origin_sdk if shell.listener != null else null
	if not _require(stage != null and sdk != null and stage.get_scene_id() == "memory_01_classic_16", "mount"):
		return
	var initial: Dictionary = stage.snapshot_world()
	if not _require(initial["flips_count"] == 0 and initial["flippable_hidden_card_numbers"].size() == 16 and _public_hidden(initial), "initial visibility"):
		return
	stage._canvas.card_clicked.emit(4)
	stage._canvas.card_clicked.emit(2)
	var shown: Dictionary = stage.snapshot_world()
	var memory: Dictionary = {}
	for c in shown["cards"]:
		if c["state"] == "revealed":
			memory[c["card_number"]] = c["symbol"]
	if not _require(memory.size() == 2 and memory.has(4) and memory.has(2) and memory[4] != memory[2] and _public_hidden(shown), "visible mismatch observed"):
		return
	var deadline := Time.get_ticks_msec() + 2500
	while stage.step_busy and Time.get_ticks_msec() < deadline:
		await process_frame
	var hidden: Dictionary = stage.snapshot_world()
	if not _require(not stage.step_busy and hidden["currently_open_card"] == null and hidden["flippable_hidden_card_numbers"].size() == 16 and _public_hidden(hidden), "mismatch rehidden"):
		return
	stage._canvas.card_clicked.emit(1)
	var open: Dictionary = stage.snapshot_world()
	if not _require(open["currently_open_card"] is Dictionary and open["currently_open_card"]["card_number"] == 1, "human opens #1"):
		return
	var matching: Array = []
	for num in memory:
		if memory[num] == open["currently_open_card"]["symbol"] and open["flippable_hidden_card_numbers"].has(num):
			matching.append(num)
	if not _require(matching == [4] and _public_hidden(open), "exactly one remembered candidate"):
		return
	var req := {"slot_id": sdk.slot_id, "epoch": sdk.current_epoch, "execution_id": "memory-known-match",
		"kind": "invoke", "method_id": "#40", "actor": "player", "args": {"card_number":matching[0]}}
	var start: Dictionary = sdk.handle_origin_execute(req)
	var duplicate_busy: Dictionary = sdk.handle_origin_execute(req)
	if not _require(start.get("state") == "executing" and duplicate_busy == start, "one accepted in-flight effect"):
		return
	deadline = Time.get_ticks_msec() + 2500
	while sdk.is_step_in_flight(req["execution_id"]) and Time.get_ticks_msec() < deadline:
		await process_frame
	var receipt: Dictionary = sdk.handle_origin_execute(req)
	var expected: Dictionary = stage.snapshot_world()
	var fresh := req.duplicate(true)
	fresh["execution_id"] = "memory-matched-card-reflip"
	var denial: Dictionary = sdk.handle_origin_execute(fresh)
	var summary: Dictionary = receipt.get("effect_summary", {})
	if not _require(receipt.get("state") == "succeeded" and summary.get("outcome") == "pair_matched" and summary.get("matched_card_numbers") == [1, 4], "settled pair receipt"):
		return
	if not _require(expected["matched_card_numbers"] == [1, 4] and expected["matched_pairs"] == 1 and expected["turns_count"] == 2 and expected["flips_count"] == 4 and expected["mismatches_count"] == 1 and expected["currently_open_card"] == null and expected["flippable_hidden_card_numbers"].size() == 14 and _public_hidden(expected), "exact board and counters"):
		return
	if not _require(denial.get("failure_reason") == "card_not_hidden" and stage.snapshot_world() == expected, "fresh illegal repeat leaves board unchanged"):
		return
	print("MEMORY_KNOWN_PAIR PASS : pair=[1,4], flips=4, turns=2, mismatches=1, remaining_hidden=14")
	shell.queue_free()
	await process_frame
	await process_frame
	quit(0)
