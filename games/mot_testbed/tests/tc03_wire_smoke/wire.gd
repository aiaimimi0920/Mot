extends SceneTree

## Frame guard observes one stable board only. Start a new guard after a mount.
class BoardGuard extends Node:
	var stage
	var baseline: Dictionary
	var expected_board: Array
	var frames := 0
	var advanced := false
	var failure := ""

	func arm(value) -> void:
		stage = value
		process_priority = 1000
		baseline = stage.snapshot_world().duplicate(true)
		expected_board = baseline["board"].duplicate()
		if baseline["format"] != "sokoban/ascii-v1" or baseline["stage_id"] != "sokoban_01_workshop" or baseline["player_pos"] != [4, 4]:
			failure = "unexpected TC03 origin board"
			return
		var row: String = expected_board[4]
		if row.substr(4, 2) != "@ ":
			failure = "right target is not empty"
			return
		expected_board[4] = row.substr(0, 4) + " @" + row.substr(6)

	func _process(_delta: float) -> void:
		check_now()

	func check_now() -> void:
		if not failure.is_empty():
			return
		if not is_instance_valid(stage):
			failure = "observed stage was freed before ending phase"
			return
		frames += 1
		var now: Dictionary = stage.snapshot_world()
		for key in ["stage_id", "grid_size", "pushes", "crates", "goals", "unplaced_crates_count", "won"]:
			if now[key] != baseline[key]:
				failure = "unintended board change: " + key
				return
		var delta: int = now["moves"] - baseline["moves"]
		if delta == 0 and not advanced and now["player_pos"] == [4, 4] and now["board"] == baseline["board"]:
			return
		if delta == 1 and now["player_pos"] == [5, 4] and now["board"] == expected_board:
			advanced = true
			return
		failure = "extra, reversed, or geometrically unexpected move"

func _initialize() -> void: run.call_deferred()
func callback(url: String, sdk, id: String, epoch: int, kind: String, args: Dictionary) -> Array:
	var allowed := RegEx.new()
	allowed.compile("^http://127[.]0[.]0[.]1:([0-9]{1,5})/g2a/v1/origin/execute$")
	var endpoint := allowed.search(url)
	if endpoint == null or endpoint.get_string(1).to_int() < 1 or endpoint.get_string(1).to_int() > 65535:
		push_error("TC03 refused non-fixture execute URL")
		return [FAILED, 0, [], PackedByteArray()]
	var http := HTTPRequest.new()
	http.timeout = 2
	root.add_child(http)
	var payload := {"slot_id":sdk.slot_id,"epoch":epoch,"execution_id":id,"kind":kind,"args":args}
	if kind == "invoke":
		payload["method_id"] = "#20"
		payload["actor"] = "player"
	http.request(url,["Content-Type: application/json"],HTTPClient.METHOD_POST,JSON.stringify({"g2a_version":"0.0.1","request_id":id,"timestamp_ms":0,"operation":"origin.execute","payload":payload}))
	var res: Array = await http.request_completed
	http.queue_free()
	return res
func wait_ack(s, id: String) -> bool:
	var until := Time.get_ticks_msec() + 3000
	while Time.get_ticks_msec() < until:
		if s._pending_text_request_id == "":
			return not id.is_empty() and s.hub_connected
		await process_frame
	return false
func run() -> void:
	var shell = load("res://main.tscn").instantiate()
	root.add_child(shell)
	await process_frame
	if not is_instance_valid(shell.listener) or shell.listener.listen_port != 0 or not shell.listener._server.is_listening() or shell.execute_url != "http://127.0.0.1:%d/g2a/v1/origin/execute" % shell.listener._server.get_local_port():
		push_error("TC03 receiver is not the shell-owned ephemeral loopback listener")
		quit(2)
		return
	print("TC03 execute_url=", shell.execute_url)
	var target := MotSokobanNLTestSuite.find_index_by_id("TC03")
	var old = shell.sdk
	var old_epoch: int = old.current_epoch
	var pos: Vector2i = shell.active_scene.player_pos
	var board_guard := BoardGuard.new()
	board_guard.arm(shell.active_scene)
	root.add_child(board_guard)
	board_guard.check_now()
	var heard: Array[String] = []
	old.ai_chat_delivered.connect(func(_a,t): heard.append(t))
	shell._send_player_command("TC03-hint")
	var rid: String = shell._pending_text_request_id
	var ack := await wait_ack(shell,rid)
	var hint := await callback(shell.execute_url,old,rid+"-hint",old_epoch,"deliver_chat",{"audience":"player_only","text":"TC03-hint-only","ai_provenance":true})
	var hint_ok: bool = ack and hint[1] == 200 and heard == ["TC03-hint-only"] and shell.active_scene.player_pos == pos and not board_guard.advanced and board_guard.failure.is_empty()
	shell._send_player_command("TC03-explicit-right")
	rid = shell._pending_text_request_id
	ack = await wait_ack(shell,rid)
	var step := await callback(shell.execute_url,old,rid+"-move",old_epoch,"invoke",{"direction":"right"})
	await create_timer(.65).timeout
	var duplicate := await callback(shell.execute_url,old,rid+"-move",old_epoch,"invoke",{"direction":"right"})
	await create_timer(.65).timeout
	var move_ok: bool = ack and step[1] == 200 and duplicate[1] == 200 and shell.active_scene.player_pos == pos + Vector2i.RIGHT
	var action_feedback: String = shell._feedback_label.text
	var action_only_ok := action_feedback.contains("向右移动") and heard == ["TC03-hint-only"]
	print("TC03 action feedback=", action_feedback, " no_action_chat=", heard == ["TC03-hint-only"])
	var after_move: Dictionary = shell.active_scene.snapshot_world().duplicate(true)
	shell._on_emergency_stop_pressed()
	await process_frame
	await process_frame
	board_guard.check_now()
	var board_ok: bool = board_guard.failure.is_empty() and board_guard.advanced and board_guard.frames > 3 and shell.active_scene.snapshot_world() == after_move
	print("TC03 board_guard ok=",board_ok," frames=",board_guard.frames," error=",board_guard.failure)
	board_guard.set_process(false)
	board_guard.queue_free()
	shell._on_game_selected(1); shell._on_game_selected(0)
	var s = shell.sdk
	pos = shell.active_scene.player_pos
	heard.clear()
	s.ai_chat_delivered.connect(func(_a,t): heard.append(t))
	var stale := await callback(shell.execute_url,s,"old-action",old_epoch,"invoke",{"direction":"right"})
	var stale_chat := await callback(shell.execute_url,s,"old-chat",old_epoch,"deliver_chat",{"audience":"player_only","text":"stale","ai_provenance":true})
	var stale_ok: bool = stale[1] == 409 and stale_chat[1] == 409 and heard.is_empty() and shell.active_scene.player_pos == pos
	shell._send_player_command("TC03-fresh")
	rid = shell._pending_text_request_id
	ack = await wait_ack(shell,rid)
	var fresh := await callback(shell.execute_url,s,rid+"-fresh",s.current_epoch,"deliver_chat",{"audience":"player_only","text":"fresh","ai_provenance":true})
	var ok: bool = target >= 0 and hint_ok and move_ok and action_only_ok and board_ok and stale_ok and ack and fresh[1] == 200 and heard == ["fresh"]
	print("TC03 index=",target," hint=",hint_ok," action=",move_ok," stale=",stale_ok," fresh=",heard, " status=", [hint[1],step[1],duplicate[1],stale[1],stale_chat[1],fresh[1]])
	shell.listener.stop_listener()
	shell.queue_free()
	await process_frame
	quit(0 if ok else 1)
