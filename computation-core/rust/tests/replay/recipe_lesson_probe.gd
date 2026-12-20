extends SceneTree
## Uses the real hall, world, label and buttons, not a parallel test-only panel.

func _initialize() -> void:
	call_deferred("exercise")

func exercise() -> void:
	var hall = load("res://hall.tscn").instantiate()
	root.add_child(hall)
	var before: Dictionary = hall.snapshot_world()
	assert(hall.picker.item_count == 101 and before.id == "05-practice")
	assert(hall.info.is_visible_in_tree() and hall.info.text.contains(before.objective))
	assert("封缸" not in before.legal)
	assert(not hall.act("封缸") and hall.snapshot_world() == before)
	print("RECIPE_LESSON ", JSON.stringify(before))
	var choice := "浓浆" if "--recipe-swapped" in OS.get_cmdline_user_args() else "底液"
	var clicked := false
	for control in hall.tray.get_children():
		if control.text == choice:
			control.pressed.emit()
			clicked = true
			break
	assert(clicked)
	var ready: Dictionary = hall.snapshot_world()
	assert(ready.state == {"水":2,"色素":4,"封缸":0} and "封缸" in ready.legal)
	assert(ready.player_step.choice == choice)
	print("RECIPE_LESSON ", JSON.stringify(ready))
	for control in hall.tray.get_children():
		if control.text == "封缸":
			control.pressed.emit()
			break
	assert(hall.snapshot_world().status == "won")
	hall.restart()
	assert(hall.snapshot_world() == before)
	print("RECIPE_LESSON_PASS")
	quit()
