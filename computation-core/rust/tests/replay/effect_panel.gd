extends SceneTree
## Independent author example. Never loads a Field Trials world, card or route.
## Controls and the public snapshot are made from the same numeric rows.

func _initialize() -> void:
	call_deferred("exercise")

func publish(cargo: bool, cap_phase: String, delta: int) -> void:
	var turn := 1 if cargo else 2
	var meter := "重量" if cargo else "水"
	var action := "装重箱" if cargo else "进水"
	var choices := ["发车", "装轻箱", "装重箱"] if cargo else ["进水"]
	var state := {"重量":1, "轻箱":1, "重箱":0, "发车":0} if cargo else {"水":2}
	var objective := "货车最多承重三；码头需要一重箱和一轻箱，发车后不能补装。" if cargo else "给储罐补水。"
	var limit := {"gauge":meter, "start":state[meter], "max":3, "phase":cap_phase}
	var changes := [{"choice":action, "gauge":meter, "phase":"action", "delta":delta}]
	if not cargo:
		changes.append({"choice":action,"gauge":meter,"phase":"end","delta":-1})
	var panel := VBoxContainer.new()
	root.add_child(panel)
	var label := Label.new()
	var phase := {"action":"操作后", "end":"拍末"}
	label.text = "%s\n第 %d 步，剩余 %d" % [objective, turn, turn+2]
	for key in state:
		label.text += "\n%s：%d" % [key, state[key]]
	label.text += "\n%s检查：%s上限 %d" % [phase[limit.phase], limit.gauge, limit.max]
	for row in changes:
		label.text += "\n%s · %s %s %+d" % [row.choice, phase[row.phase], row.gauge, row.delta]
	panel.add_child(label)
	for choice in choices:
		var button := Button.new()
		button.text = choice
		panel.add_child(button)
	await process_frame
	var buttons := []
	for child in panel.get_children():
		if child is Button and child.is_visible_in_tree():
			buttons.append(child.text)
	if not label.is_visible_in_tree() or buttons != choices:
		push_error("Missing author preview controls")
		quit(1)
		return
	var snapshot := {"turn":turn,"status":"playing","remaining":turn+2,
		"objective":objective,"state":state,"legal":buttons,
		"visible_effects":{"kind":"gauge_caps_v1","for_turn":turn,
			"checks":[limit],"changes":changes}}
	print("EFFECT_PANEL ", JSON.stringify({"label":label.text, "trial":snapshot}))
	panel.queue_free()

func exercise() -> void:
	await publish(true, "action", 2)
	await publish(true, "action", 3)
	await publish(false, "action", 2)
	await publish(false, "end", 2)
	quit()
