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
		assert(before.id == "%02d-%02d" % [i / 10 + 1,i % 10 + 1])
		var button: Button = hall.tray.get_child(0)
		assert(button.text in before.legal)
		button.pressed.emit()
		assert(hall.world.turn == 1)
		hall.restart()
		assert(hall.world.observe() == before)
	print("TRIAL_UI 100")
	quit()
