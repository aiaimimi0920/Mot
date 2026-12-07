extends Node
## Test observer in a private copy. Only press the existing player's command button.
var ready_seen := false
var clicked := false
var stopping := false
var changed_board := false
var last_surface := ""

func mark(name: String) -> void:
	var f := FileAccess.open("res://" + name, FileAccess.WRITE)
	f.store_8(1)
	f.close()

func _process(_dt: float) -> void:
	var scene := get_tree().current_scene
	if not scene or not scene.get("is_delivery_ready") or stopping:
		return
	if not ready_seen:
		ready_seen = true
		scene.origin_sdk.outbound_accepted.connect(func(op, _id, payload):
			if changed_board and op == "origin.sync":
				mark("change.ack")
			if clicked and op == "origin.player_event" and payload.get("kind") == "player_command":
				mark("command.ack"))
		mark("game.ready")
	if OS.get_environment("MOT_PANEL_MANUAL")=="1":
		set_process(false)
		return
	if FileAccess.file_exists("res://observe-surface.fixture"):
		var box: RichTextLabel = scene.get("_log_box")
		var status: Label = scene.get("_status_label")
		if box and status and box.is_visible_in_tree() and status.is_visible_in_tree():
			var chat := []
			for line in box.get_parsed_text().split("\n"):
				if line.begins_with("[AI Companion ->"):
					chat.append(line)
			var state := JSON.stringify({"chat": chat, "status": status.text})
			if last_surface != state:
				print("CHEST_SURFACE ", state)
				last_surface = state
	if not clicked and FileAccess.file_exists("res://player.request"):
		var b: Button = scene.find_child("ChestCommand", true, false)
		if not b or b.disabled or not b.is_visible_in_tree():
			return
		clicked = true
		b.pressed.emit()
	if not changed_board and FileAccess.file_exists("res://change.fixture"):
		var b: Button = scene.find_child("WorkshopAlert", true, false)
		if b and not b.disabled and b.is_visible_in_tree():
			changed_board = true
			b.pressed.emit()
	if FileAccess.file_exists("res://stop.fixture"):
		stopping = true
		scene.request_shutdown()
