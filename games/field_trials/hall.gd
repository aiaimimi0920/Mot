extends VBoxContainer

const World = preload("world.gd")
var cards := World.catalog()
var world := World.new()
var picker := OptionButton.new()
var number := SpinBox.new()
var info := Label.new()
var gauges := GridContainer.new()
var tray := HFlowContainer.new()
var bridge: Node
const GROUPS := ["探索导航","机关解谜","限时移动","战术回合","资源制作","物流库存","合作护送","观察记忆","事件恢复","多目标调度"]

func _ready() -> void:
	var header := Label.new()
	header.text = "百境试炼   /   FIELD TRIALS"
	header.add_theme_font_size_override("font_size", 30)
	add_child(header)
	var bar := HBoxContainer.new()
	add_child(bar)
	bar.add_child(picker)
	for id in cards:
		picker.add_item(id + "   " + GROUPS[int(id.left(2))-1] + " · " + cards[id][1])
	picker.item_selected.connect(func(_i): restart())
	bar.add_child(number)
	number.prefix = "Seed"
	number.max_value = 999999
	number.value = 42
	var reset := Button.new()
	reset.text = "按种子重新开始"
	reset.pressed.connect(restart)
	bar.add_child(reset)
	info.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	add_child(info)
	gauges.columns = 3
	add_child(gauges)
	add_child(tray)
	for arg in OS.get_cmdline_user_args():
		if arg.begins_with("--trial="):
			var index := cards.keys().find(arg.trim_prefix("--trial="))
			if index < 0:
				push_error("Unknown trial ID: " + arg)
				get_tree().quit(2)
				return
			picker.select(index)
	restart()
	if "--hub" in OS.get_cmdline_user_args():
		picker.disabled = true
		reset.disabled = true
		number.editable = false
		var script = load("res://online/bridge.gd")
		assert(script != null, "Use the staged Hub project")
		bridge = script.new()
		add_child(bridge)
		bridge.start(self)

func restart() -> void:
	world.begin(cards[cards.keys()[picker.selected]], int(number.value))
	refresh()

func act(choice: String) -> bool:
	if not world.play(choice):
		return false
	refresh()
	return true

func refresh() -> void:
	var obs := world.observe()
	info.text = "%s\n%s\n第 %d 步　剩余 %d　%s" % [obs.title,obs.objective,obs.turn,obs.remaining,obs.status]
	if obs.status != "playing":
		info.text += "　得分 %d" % world.score
	for container in [gauges, tray]:
		for child in container.get_children():
			container.remove_child(child)
			child.queue_free()
	for k in obs.state:
		var label := Label.new()
		label.custom_minimum_size.x = 220
		label.text = "%s　%s" % [k,obs.state[k]]
		gauges.add_child(label)
	for k in obs.legal:
		var b := Button.new()
		b.text = k
		b.pressed.connect(func():
			if act(k) and bridge != null:
				bridge.changed())
		tray.add_child(b)
