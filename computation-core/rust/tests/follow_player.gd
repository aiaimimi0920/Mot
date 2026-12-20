extends Node
## A local player, not an Agent actuator. The empty marker only releases a turn.
## Never take a button name from the controller, ticket, fixture or previous note.
var bridge: Node
var clicks := 0
var recorded := -1

func attach(host: Node) -> void:
	bridge = host
	host.add_child(self)

func reject(message: String) -> void:
	push_error(message)
	get_tree().quit(2)

func _process(_dt: float) -> void:
	if recorded != clicks:
		# Audit the public board independently of the text used to select a button.
		var obs: Dictionary = bridge.hall.snapshot_world()
		var info: Label = bridge.hall.info
		var headline := "第 %d 步　剩余 %d　%s" % [obs.turn, obs.remaining, obs.status]
		if obs.turn != clicks or not info.is_visible_in_tree() or not info.text.contains(headline) \
				or not info.text.contains(obs.objective):
			reject("unexpected follow board")
			return
		var visible := []
		for child in bridge.hall.tray.get_children():
			if child is Button and child.is_visible_in_tree() and not child.disabled:
				visible.append(child.text)
		if visible != obs.legal:
			reject("buttons disagree with public frame")
			return
		print("FOLLOW_FRAME ", JSON.stringify({"turn": obs.turn, "remaining": obs.remaining,
			"status": obs.status, "legal": visible, "state": obs.state,
			"objective": str(obs.objective).sha256_text()}))
		recorded = clicks
	var marker := "res://player-step-%d" % clicks
	if not FileAccess.file_exists(marker):
		return
	var reply := get_tree().current_scene.find_child("PaceReply", true, false) as Label
	if not reply or not reply.is_visible_in_tree() or not FileAccess.get_file_as_string(marker).is_empty():
		reject("missing visible answer or nonempty marker")
		return
	var line := reply.text.get_slice("\n", 0)
	var options: Array[Button] = []
	for child in bridge.hall.tray.get_children():
		if child is Button and child.is_visible_in_tree() and not child.disabled \
				and line.contains("「%s」" % child.text):
			options.append(child)
	if options.size() != 1:
		reject("answer does not identify a unique visible button")
		return
	clicks += 1
	options[0].pressed.emit()
	print("HINT_PLAYER_STEP ", clicks)
