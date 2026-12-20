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
	var replan := OS.get_environment("MOT_TEST_REPLAN") == "1"
	var estimate := OS.get_environment("MOT_TEST_ESTIMATE") == "1"
	var profile := OS.get_environment("MOT_TEST_RELEARN")
	var journey := OS.get_environment("MOT_TEST_JOURNEY")
	if teammate or replan or estimate or not profile.is_empty() or not journey.is_empty():
		# Fixed player's choices, independent of any Rust reply or ticket.
		var pick := "堵孔" if count == 1 else "充气"
		if journey in ["journey-rail","journey-blocked"]:
			pick = ["验联票","乘支线","换干线"][count]
		elif journey in ["journey-reset","journey-short"]:
			pick = ["取牌","整理","取牌","穿闸","交牌"][count]
		elif journey == "journey-gate":
			pick = ["取牌","穿闸","交牌"][count]
		elif journey == "journey-stall":
			pick = ["取牌","取牌","取牌","穿闸","交牌"][count]
		elif journey == "stage-winch":
			pick = ["压柄","拉盘","压柄","拉盘"][count]
		elif journey == "stage-winch-stall":
			pick = ["压柄","压柄","压柄","拉盘","压柄","拉盘"][count]
		elif journey == "stage-rework":
			pick = ["加工","加工","复检","装箱"][count]
		elif journey == "stage-rework-stall":
			pick = ["加工","加工","复检","复检","复检","装箱"][count]
		elif journey == "pair-renamed":
			pick = "晴空"
		elif journey in ["pair-swap","pair-target"]:
			pick = "白键"
		elif journey == "pair-stall":
			pick = ["青键","青键","白键","青键","灰键"][count]
		elif journey in ["pair-heat","pair-tight"]:
			pick = "青键"
		elif journey == "multi-free":
			pick = "快制"
		elif journey == "multi-wide":
			pick = ["快制","稳制"][count]
		elif journey in ["multi-cool","multi-short"]:
			pick = ["稳制","稳制","快制"][count]
		elif journey == "multi-wait":
			pick = ["等候","等候","等候","快制","快制"][count]
		elif journey == "multi-four":
			pick = ["快制","稳制","稳制"][count]
		elif journey in ["trigger-high","trigger-chain","trigger-short"]:
			pick = "快制"
		elif journey in ["trigger-low","trigger-reverse"]:
			pick = "稳制"
		elif journey == "trigger-lock":
			pick = ["稳制","快制"][count]
		elif journey == "trigger-gate":
			pick = ["快制","稳制"][count]
		elif journey == "trigger-drift":
			pick = ["快制","散热","稳制"][count]
		elif journey.begins_with("bias-"):
			pick = "制件"
		elif journey.begins_with("risk-"):
			pick = "稳制" if count == 3 and journey in ["risk-early","risk-now"] else "快制"
		elif journey.begins_with("adapt-"):
			pick = "快制"
			if journey == "adapt-equal" and count >= 3:
				pick = "精制" if count == 3 else "稳制"
			elif journey != "adapt-clear" and count >= 4:
				pick = "精制" if count == 4 and journey == "adapt-known" else "稳制"
		elif replan:
			pick = ["运二","运二","运一","退一","运二","运二"][count]
		elif estimate:
			pick = ["底液","底液","浓浆","浓浆","底液","底液","底液","封缸"][count]
		elif profile.begins_with("review-"):
			pick = ["蓄力","蓄力","蓄力","微调","微调","微调","微调","蓄力"][count]
			if count == 5 and profile in ["review-switch","review-stay","review-other"]:
				pick = "蓄力"
		elif profile.begins_with("route-"):
			var charges := 2 if profile in ["route-room","route-tight"] else 3
			pick = "蓄力" if count < charges or (count == 5 and profile == "route-cross") else "微调"
		elif not profile.is_empty():
			pick = "微调"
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
