extends "sokoban_player.gd"
## Local player inputs only; the Agent receives neither these keys nor the logs.
var phase := 0

func _process(delta: float) -> void:
	super(delta)
	if phase in [0, 2] and FileAccess.file_exists("res://manual-%d.fixture" % phase):
		var before := phase
		phase += 1
		connection.stop_acknowledged.connect(func(): _play_keys(before), CONNECT_ONE_SHOT)
		emergency_stop()
	elif phase in [1, 3] and FileAccess.file_exists("res://ask-%d.fixture" % phase):
		phase += 1
		if not request_agent("看看当前棋盘，有可靠的下一步吗？"):
			push_error("Local request rejected")

func _play_keys(before: int) -> void:
	var keys := ["up","right","right","right","up","left"] if before == 0 else ["down","left","up","left","up","right","right","right"]
	for key in keys:
		if not manual_move(key):
			push_error("Local player move rejected")
			return
	print("SOKOBAN_LOCAL_MOVES ", snapshot_world()["moves"])
	preload("registration_probe.gd").mark("manual%d" % before)
