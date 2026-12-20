extends SceneTree

func _initialize() -> void:
	call_deferred("exercise")

func exercise() -> void:
	var hall = load("res://hall.tscn").instantiate()
	root.add_child(hall)
	assert(hall.picker.item_count == 100)
	for i in range(100):
		hall.picker.select(i)
		hall.picker.item_selected.emit(i)
		var before: Dictionary = hall.world.observe()
		assert(hall.snapshot_world().player_step == {"turn":0,"choice":null})
		assert(before.id == "%02d-%02d" % [i / 10 + 1,i % 10 + 1])
		var button: Button = hall.tray.get_child(0)
		assert(button.text in before.legal)
		button.pressed.emit()
		assert(hall.world.turn == 1)
		var after: Dictionary = hall.snapshot_world()
		# The Origin SDK rejects StringName dictionary keys before origin.sync.
		if not after.keys().all(func(k): return typeof(k) == TYPE_STRING):
			push_error("Trial snapshot has a non-String key")
			quit(1)
			return
		assert(after.player_step == {"turn":1,"choice":button.text})
		assert(hall.info.text.contains("刚才按了「%s」" % button.text))
		assert(not hall.act("INVALID") and hall.snapshot_world() == after)
		hall.restart()
		assert(hall.world.observe() == before)
		assert(hall.snapshot_world().player_step == {"turn":0,"choice":null})
		assert(not hall.info.text.contains("刚才按了"))
		assert(hall.act(before.legal[0]))
		assert(hall.snapshot_world().player_step == {"turn":1,"choice":null})
	print("TRIAL_UI 100")
	quit()
