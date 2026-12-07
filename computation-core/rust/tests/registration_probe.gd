extends RefCounted
## Test observer only: the packaged connection, not the probe, owns readiness.
static func attach(connection: Node) -> void:
	print("TRIAL_START bridge_entered")
	connection.sdk.ai_chat_delivered.connect(func(audience, text):
		if OS.get_environment("MOT_TEST_VOICE") == "1":
			# Only public counters and delivery audience; do not inspect text.
			var public_board: Dictionary = connection.get_parent().snapshot_world()
			print("VOICE_EVENT ", public_board["moves"], " ", int(public_board["won"]), " ", int(audience == "player_only"))
			return
		print("TRIAL_CHAT_PLAYER_ONLY" if audience == "player_only" else "TRIAL_CHAT_WRONG_AUDIENCE")
		if text == "我这次没算出可靠的下一步，不代表这盘无解。":
			print("SOKOBAN_NOTICE budget")
		if text == "有个箱子卡在不是目标的墙角，已经推不出来了。这盘我给不了通关提示。":
			print("SOKOBAN_NOTICE corner")
		if text == "最后一个箱子也到位了！这一关过了。":
			var board: Dictionary = connection.get_parent().snapshot_world()
			print("SOKOBAN_CELEBRATION ", board["moves"] if board["won"] and audience == "player_only" else -1)
		# Assert what reached the game, even when the automatic tick observed the
		# outcome first. Never log raw messages or pass this oracle to the Agent.
		if text in ["过关了！", "这局先歇一下也好。"]:
			var world: Dictionary = connection.get_parent().snapshot_world()
			var cue := "public_win" if text == "过关了！" else "public_loss"
			print("TRIAL_QUIET ", cue, " ", world.get("turn", world.get("moves"))))
	connection.sdk.outbound_accepted.connect(func(op, _id, _payload):
		if op in ["origin.capabilities", "origin.sync", "origin.player_event"]:
			print("TRIAL_ACK ", op))
	connection.sdk.outbound_failed.connect(func(op, _id, _payload, status, transport):
		print("TRIAL_TRANSPORT_FAILURE ", op, " http=", status, " transport=", transport))
	connection.state_changed.connect(func():
		if connection.is_ready:
			mark("ready")
		elif not connection.startup_error.is_empty():
			# Never copy free text, player messages, endpoint URLs or tokens.
			mark("failed")
		elif connection.published:
			print("TRIAL_START published"))

static func mark(state: String) -> void:
	print("TRIAL_REGISTRATION ", state)
	var marker := FileAccess.open("res://registration." + state, FileAccess.WRITE)
	if marker == null:
		push_error("Cannot write test registration marker: %s" % FileAccess.get_open_error())
	else:
		marker.close()
