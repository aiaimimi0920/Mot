extends Node
## Synthetic player only: click a visible button, never call Core or inspect rules.
var count := 0
var bridge: Node

func attach(host: Node) -> void:
	bridge = host
	host.add_child(self)
	host.connection.sdk.ai_chat_delivered.connect(func(audience, text):
		if audience == "player_only" and host.companion_line.visible and host.companion_line.text == text:
			print("HINT_LABEL ", text.sha256_text())
			if OS.get_environment("MOT_TEST_TEAMMATE") == "1":
				print("TEAM_LABEL ", host.snapshot_world().turn, " ", text.sha256_text())
			if text in ["这次没过。想再试一遍，还是先歇一会儿？", "这局可以先放下；想再试时，我们换个走法。"]:
				var visible: Dictionary = host.snapshot_world()
				print("LOSS_LABEL ", visible.get("status"), " ", visible.get("turn"), " ", text.sha256_text()))

func _process(_dt: float) -> void:
	var marker := "res://player-step-%d" % count
	if not FileAccess.file_exists(marker):
		return
	var tray: Node = bridge.hall.tray
	if tray.get_child_count() == 0:
		return
	var button := tray.get_child(0) as Button
	var teammate := OS.get_environment("MOT_TEST_TEAMMATE") == "1"
	if teammate:
		# Fixed player's choices, independent of any Rust reply or ticket.
		var pick := "堵孔" if count == 1 else "充气"
		button = null
		for item in tray.get_children():
			if item is Button and item.text == pick:
				button = item
				break
	if button == null or button.disabled or not button.is_visible_in_tree():
		return
	count += 1
	button.pressed.emit()
	if teammate:
		var view: Dictionary = bridge.snapshot_world()
		print("TEAM_PUBLIC ", view.turn, " ", view.state["孔"], " ", view.state["气"])
		if count == 4:
			var done := FileAccess.open("res://teammate-finished", FileAccess.WRITE)
			done.store_8(1)
			done.close()
	print("HINT_PLAYER_STEP ", count)
