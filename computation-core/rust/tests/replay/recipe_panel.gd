extends SceneTree
## Opt-in authored comparison, separate from the original catalog and recordings.

func _initialize() -> void:
	call_deferred("exercise")

func publish(mode: String, doses: Array[int], water: int, pigment: int) -> void:
	var choices: Array[String] = ["浓浆", "封缸", "底液"]
	if mode == "swapped":
		choices.reverse()
	var state := {"水": water, "色素": pigment, "封缸": 0}
	var brief := "染料浓度是色素与水的比例，订单需要两份水配四份色素。"
	if mode != "missing":
		brief = ("多表目标：水=2，色素=4，封缸=1。按键效果：底液（水+%d，色素+1，封缸+0）；" +
			"浓浆（水+%d，色素+1，封缸+0）；封缸（水+0，色素+0，封缸+1）。" +
			"按键前提：封缸（水=2，色素=4）。读数不得为负。") % [doses[0], doses[1]]
	var panel := VBoxContainer.new()
	root.add_child(panel)
	var objective := Label.new()
	objective.text = brief
	panel.add_child(objective)
	var readings := Label.new()
	readings.text = "水：%d，色素：%d，封缸：0" % [water, pigment]
	panel.add_child(readings)
	for choice in choices:
		var button := Button.new()
		button.text = choice
		panel.add_child(button)
	await process_frame
	var visible_buttons: Array[String] = []
	for child in panel.get_children():
		if child is Button and child.is_visible_in_tree():
			visible_buttons.append(child.text)
	if not objective.is_visible_in_tree() or not readings.is_visible_in_tree() or visible_buttons != choices:
		push_error("Missing public recipe panel controls")
		quit(1)
		return
	print("RECIPE_PANEL ", JSON.stringify({"mode":mode,"visible_brief":objective.text,
		"visible_readings":readings.text,"trial":{"objective":brief,"state":state,
		"legal":visible_buttons,"turn":1,"remaining":2,"status":"playing"}}))
	panel.queue_free()

func exercise() -> void:
	await publish("normal", [2, 0], 0, 3)
	await publish("swapped", [0, 2], 0, 3)
	await publish("missing", [2, 0], 0, 3)
	await publish("ready", [2, 0], 2, 4)
	quit()
