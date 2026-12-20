extends VBoxContainer

const World = preload("world.gd")
const JumpLesson = preload("jump_lesson.gd")
const LampLesson = preload("lamp_lesson.gd")
const RecipeLesson = preload("recipe_lesson.gd")
const SaltLesson = preload("salt_lesson.gd")
const RappelLesson = preload("rappel_lesson.gd")
const ChargeLesson = preload("charge_lesson.gd")
const ExposureLesson = preload("exposure_lesson.gd")
const CompassLesson = preload("compass_lesson.gd")
var cards := World.catalog()
var lamp_rule := LampLesson.default_rule()
var salt_rule := SaltLesson.default_rule()
var rappel_rule := RappelLesson.default_rule()
var exposure_rule := ExposureLesson.default_rule()
var compass_rule := CompassLesson.default_rule()
var world := World.new()
var picker := OptionButton.new()
var number := SpinBox.new()
var info := Label.new()
var gauges := GridContainer.new()
var tray := HFlowContainer.new()
var bridge: Node
var player_choice := ""
const GROUPS := ["探索导航","机关解谜","限时移动","战术回合","资源制作","物流库存","合作护送","观察记忆","事件恢复","多目标调度"]

func _ready() -> void:
	var args := OS.get_cmdline_user_args()
	# Practice is local and opt-in. The shipped catalog and Hub levels stay unchanged.
	if "--jump-practice" in args and not "--hub" in args:
		cards[JumpLesson.ID] = JumpLesson.card(JumpLesson.default_rule("--jump-heavy" in args))
	if "--recipe-practice" in args and not "--hub" in args:
		cards[RecipeLesson.ID] = RecipeLesson.card("--recipe-swapped" in args)
	if "--lamp-practice" in args and not "--hub" in args:
		lamp_rule = LampLesson.default_rule("--lamp-inverted" in args)
		cards[LampLesson.ID] = LampLesson.card(lamp_rule)
	if "--salt-practice" in args and not "--hub" in args:
		cards[SaltLesson.ID] = SaltLesson.card(salt_rule)
	if "--rappel-practice" in args and not "--hub" in args:
		rappel_rule = RappelLesson.default_rule("--rappel-minus" in args)
		cards[RappelLesson.ID] = RappelLesson.card(rappel_rule)
	if "--charge-practice" in args and not "--hub" in args:
		cards[ChargeLesson.ID] = ChargeLesson.card(ChargeLesson.default_rule("--charge-triple" in args))
	if "--exposure-practice" in args and not "--hub" in args:
		exposure_rule = ExposureLesson.default_rule("--exposure-inverted" in args)
		cards[ExposureLesson.ID] = ExposureLesson.card(exposure_rule)
	if "--compass-practice" in args and not "--hub" in args:
		compass_rule = CompassLesson.default_rule("--compass-inverted" in args)
		cards[CompassLesson.ID] = CompassLesson.card(compass_rule)
	var header := Label.new()
	header.text = "百境试炼   /   FIELD TRIALS"
	header.add_theme_font_size_override("font_size", 30)
	add_child(header)
	var bar := HBoxContainer.new()
	add_child(bar)
	bar.add_child(picker)
	for id in cards:
		picker.add_item(id + "   " + GROUPS[int(id.left(2))-1] + " · " + cards[id][1])
	if "--salt-practice" in args and cards.has(SaltLesson.ID):
		picker.select(cards.keys().find(SaltLesson.ID))
	elif "--lamp-practice" in args and cards.has(LampLesson.ID):
		picker.select(cards.keys().find(LampLesson.ID))
	elif "--rappel-practice" in args and cards.has(RappelLesson.ID):
		picker.select(cards.keys().find(RappelLesson.ID))
	elif "--charge-practice" in args and cards.has(ChargeLesson.ID):
		picker.select(cards.keys().find(ChargeLesson.ID))
	elif "--exposure-practice" in args and cards.has(ExposureLesson.ID):
		picker.select(cards.keys().find(ExposureLesson.ID))
	elif "--compass-practice" in args and cards.has(CompassLesson.ID):
		picker.select(cards.keys().find(CompassLesson.ID))
	elif "--jump-practice" in args and cards.has(JumpLesson.ID):
		picker.select(cards.keys().find(JumpLesson.ID))
	elif "--recipe-practice" in args and cards.has(RecipeLesson.ID):
		picker.select(cards.keys().find(RecipeLesson.ID))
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
	player_choice = ""
	refresh()

func act(choice: String, from_button := false) -> bool:
	if not world.play(choice):
		return false
	# Bridge effects also use act(), but are not local button presses.
	player_choice = choice if from_button else ""
	refresh()
	return true

func snapshot_world() -> Dictionary:
	var obs := world.observe()
	obs["player_step"] = {"turn":obs.turn, "choice":null if player_choice.is_empty() else player_choice}
	if obs.id == SaltLesson.ID:
		obs["visible_reserve"] = SaltLesson.public_reserve(obs, salt_rule)
	elif obs.id == LampLesson.ID:
		obs["visible_phase"] = LampLesson.public_phase(obs, lamp_rule)
	elif obs.id == RappelLesson.ID:
		obs["visible_calibration"] = RappelLesson.public_calibration(obs, rappel_rule)
	elif obs.id == ExposureLesson.ID:
		obs["visible_exposure"] = ExposureLesson.public_exposure(obs, exposure_rule)
	elif obs.id == CompassLesson.ID:
		obs["visible_compass"] = CompassLesson.public_compass(obs, compass_rule)
	return obs

func refresh() -> void:
	var obs := snapshot_world()
	var header_lines := "%s\n%s" % [obs.title, obs.objective]
	if obs.has("visible_reserve"):
		header_lines += "\n%s" % SaltLesson.format_reserve(obs.visible_reserve)
	if obs.has("visible_phase"):
		header_lines += "\n%s" % LampLesson.format_phase(obs.visible_phase)
	if obs.has("visible_calibration"):
		header_lines += "\n%s" % RappelLesson.format_calibration(obs.visible_calibration)
	if obs.has("visible_exposure"):
		header_lines += "\n%s" % ExposureLesson.format_exposure(obs.visible_exposure)
	if obs.has("visible_compass"):
		header_lines += "\n%s" % CompassLesson.format_compass(obs.visible_compass)
	info.text = "%s\n第 %d 步　剩余 %d　%s" % [header_lines,obs.turn,obs.remaining,obs.status]
	if obs.player_step.choice != null:
		info.text += "　刚才按了「%s」" % obs.player_step.choice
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
			if act(k, true) and bridge != null:
				bridge.changed())
		tray.add_child(b)
