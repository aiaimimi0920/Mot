extends "sokoban_scene.gd"
## Synthetic player drives the same scene entry point as the command button.
var requested := false
var takeover := false
var resumed := false

func _ready() -> void:
	preload("registration_probe.gd").attach(connection)
	super()

func _process(_delta: float) -> void:
	if not requested and FileAccess.file_exists("res://player-command.fixture"):
		requested = true
		if not request_agent("只建议公开棋盘上的下一步。"):
			push_error("Synthetic player command rejected")
	if not _shutting_down and FileAccess.file_exists("res://stop.fixture"):
		request_shutdown()
	if not takeover and FileAccess.file_exists("res://takeover.fixture"):
		takeover = true
		connection.stop_acknowledged.connect(_manual_alternative, CONNECT_ONE_SHOT)
		emergency_stop()
	if not resumed and FileAccess.file_exists("res://resume-advice.fixture"):
		resumed = true
		if not request_agent("看看现在这一步。"):
			push_error("Resume request rejected")

func _manual_alternative() -> void:
	# Player input only. No coordinates, direction or effect are sent to the Agent.
	if manual_move("right"):
		print("SOKOBAN_MANUAL right ", snapshot_world()["moves"])
		preload("registration_probe.gd").mark("manual")
	else:
		push_error("Manual move rejected")

func _message(text: String) -> void:
	if not text.begins_with("[Agent] "):
		super(text)
	else:
		_ui.show_message(text) # Deliver normally without logging raw chat.
