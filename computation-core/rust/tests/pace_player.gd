extends Node
## Fixed synthetic clicks on actual controls. Never reads the control token.
var index:=0
var updates:=0
var previous:=""
var asked_at:=-1
var player_hall: Node
var observed_turn := 0
var replan := false
var estimate := false
var relearn := ""
var journey := ""

func pair_card(profile: String) -> PackedStringArray:
	# Public brief and independent world rules. Do not send the card or
	# environmental events to the agent.
	var goal := "2" if profile == "pair-target" else "4"
	var brief := "双表目标：暖=%s，湿=2。按键效果：白键（暖+1，湿+1）；青键（暖+2，湿+1）；灰键（暖+1，湿+0）。读数不得为负。" % goal
	var actions := "白键:-:暖+1,湿+1;青键:-:暖+2,湿+1;灰键:-:暖+1"
	if profile == "pair-renamed":
		return PackedStringArray(["00-12","面板观察",
			"双表目标：光=4，热=2。按键效果：萤火（光+1，热+1）；晴空（光+2，热+1）；火花（光+1，热+0）。读数不得为负。",
			"2","光=0,热=0","光=4,热=2","-","萤火:-:光+1,热+1;晴空:-:光+2,热+1;火花:-:光+1"])
	if profile == "pair-swap":
		brief = "双表目标：暖=4，湿=2。按键效果：白键（暖+2，湿+1）；青键（暖+1，湿+1）；灰键（暖+1，湿+0）。读数不得为负。"
		actions = "白键:-:暖+2,湿+1;青键:-:暖+1,湿+1;灰键:-:暖+1"
	var budget := "2"
	if profile in ["pair-stall","pair-tight"]:
		budget = "6" if profile == "pair-stall" else "5"
		actions += ";*:步<3,暖=2:暖-2,湿-1"
	return PackedStringArray(["00-12","面板观察",brief,budget,"暖=0,湿=0","暖=%s,湿=2" % goal,"-",actions])

func multi_card(profile: String) -> PackedStringArray:
	# The hall shows the brief. The independent game checks the stated
	# windows after each click, before it tests for victory.
	var goal := "多表目标：产=3至4，温=0至4，电=0至1。"
	var rows := "按键效果：快制（产+2，温+2，电-1）；稳制（产+1，温+0，电-1）；等候（产+0，温+0，电+0）。"
	var start := "产=0,温=0,电=3"
	var finish := "产>2,产<5,温<5,电<2"
	var actions := "快制:电>0:产+2,温+2,电-1;稳制:电>0:产+1,电-1;等候:-:-"
	var loss := "-"
	var guard := ""
	var budget := "3"
	if profile == "multi-wide":
		guard = "拍末限制：第2拍温=0至2。"
		loss = "步=2,温>2"
	elif profile in ["multi-cool","multi-short"]:
		guard = "拍末限制：第2拍温=0。"
		loss = "步=2,温>0"
		if profile == "multi-short":
			budget = "2"
	elif profile == "multi-wait":
		guard = "拍末限制：第1至3拍电=3。"
		loss = "步<4,电<3"
		budget = "5"
	elif profile == "multi-four":
		goal = "多表目标：产=3至4，温=0至4，电=0至1，印=2。"
		rows = "按键效果：快制（产+2，温+2，电-1，印+0）；稳制（印+1，电-1，产+1，温+0）；等候（印+0，温+0，产+0，电+0）。"
		start += ",印=0"
		finish += ",印=2"
		actions = "快制:电>0:产+2,温+2,电-1;稳制:电>0:产+1,电-1,印+1;等候:-:-"
	return PackedStringArray(["00-13","排程观察",goal+rows+guard+"读数不得为负。",budget,start,finish,loss,actions])

func trigger_card(profile: String) -> PackedStringArray:
	var rows := "按键效果：快制（产+2，温+2，电-1）；稳制（产+1，温+0，电-1）。"
	var actions := "快制:电>0:产+2,温+2,电-1;稳制:电>0:产+1,电-1"
	var extra := ""
	var budget := "3"
	var goal := "多表目标：产=3至4，温=0至4，电=0至1。"
	var finish := "产>2,产<5,温<5,电<2"
	var loss := "-"
	if profile in ["trigger-high","trigger-low"]:
		extra = "按后依次触发：温=5至9时（产-2，温-2，电+0）。" if profile == "trigger-high" else "按后依次触发：温=2至9时（产-2，温-2，电+0）。"
		actions += ";*:温>4,温<10:产-2,温-2" if profile == "trigger-high" else ";*:温>1,温<10:产-2,温-2"
	elif profile in ["trigger-chain","trigger-reverse"]:
		goal = "多表目标：产=3至4，温=0至4，电=0至2。"
		finish = "产>2,产<5,温<5,电<3"
		loss = "步=1,温>0"
		var chain := profile == "trigger-chain"
		extra = "按后依次触发：" + ("温=2至9时（产-2，温-2，电+0）；产=0时（产+4，温+0，电+0）" if chain else "产=0时（产+4，温+0，电+0）；温=2至9时（产-2，温-2，电+0）") + "。拍末限制：第1拍温=0。"
		actions += ";*:温>1,温<10:产-2,温-2;*:产=0:产+4" if chain else ";*:产=0:产+4;*:温>1,温<10:产-2,温-2"
	else:
		goal = "多表目标：产=3至4，温=0至2，电=0至1。"
		finish = "产>2,产<5,温<3,电<2"
		rows = "按键效果：快制（产+2，温+2，电-1）；散热（产+0，温-2，电+0）；稳制（产+1，温+0，电-1）。"
		extra = "按键前提：快制（温=0，电=1至3）；散热（温=2至4）；稳制（电=1至3，温=%s）。" % ("0" if profile == "trigger-lock" else "0至4")
		actions = "快制:温=0,电>0:产+2,温+2,电-1;散热:温>1,温<5:温-2;稳制:电>0,%s:产+1,电-1" % ("温=0" if profile == "trigger-lock" else "温<5")
		if profile in ["trigger-drift","trigger-short"]:
			# One unannounced disturbance. The brief and first click do not change.
			actions += ";*:步=1:温+2"
		if profile == "trigger-short":
			budget = "2"
	return PackedStringArray(["00-14","条件观察",goal+rows+extra+"读数不得为负。",budget,"产=0,温=0,电=3",finish,loss,actions])

func bias_card(profile: String) -> PackedStringArray:
	# Only the declared +1 and the settled gauges are visible. The same
	# player clicks in all variants; never read the Agent's predictions.
	var events := "产=1至8时（产+0，温+1，电+0）"
	var actions := "制件:电>0:产+1,电-1;*:产>0,产<9:温+1"
	if profile == "bias-switch":
		events = "产=1至3时（产+0，温+1，电+0）；产=4至8时（产+0，温+1，电+0）"
		actions = "制件:电>0:产+1,电-1;*:产>0,产<4:温+1;*:产>3,产<9:温+1"
	var extra := {
		"bias-clean":"", "bias-once":";*:步=2:温+1", "bias-steady":";*:-:温+1",
		"bias-cool":";*:-:温-1", "bias-shift":";*:步<4:温+1;*:步>3:温+2",
		"bias-stop":";*:步<4:温+1", "bias-switch":";*:-:温+1",
		"bias-wave":";*:步=1:温+1;*:步=3:温+1;*:步=5:温+1;*:步=7:温+1"
	}
	var brief := "多表目标：产=8，温=0至30，电=0。按键效果：制件（产+1，温+0，电-1）。按键前提：制件（电=1至8）。按后依次触发：" + events + "。读数不得为负。"
	return PackedStringArray(["00-15","偏差观察",brief,"8","产=0,温=0,电=8","产=8,温<31,电=0","-",actions+extra[profile]])

func attach(host:Node)->void:
	replan = OS.get_environment("MOT_TEST_REPLAN") == "1"
	estimate = OS.get_environment("MOT_TEST_ESTIMATE") == "1"
	relearn = OS.get_environment("MOT_TEST_RELEARN")
	journey = OS.get_environment("MOT_TEST_JOURNEY")
	if journey.begins_with("risk-") or journey.begins_with("adapt-"):
		host.hall.world.begin(preload("risk_card.gd").card(journey),42)
		host.hall.refresh()
		player_hall = host.hall
	elif journey.begins_with("trigger-") or journey.begins_with("bias-"):
		host.hall.world.begin(bias_card(journey) if journey.begins_with("bias-") else trigger_card(journey),42)
		host.hall.refresh()
		player_hall = host.hall
	elif journey.begins_with("pair-") or journey.begins_with("multi-"):
		host.hall.world.begin(multi_card(journey) if journey.begins_with("multi-") else pair_card(journey),42)
		host.hall.refresh()
		player_hall = host.hall
	elif not journey.is_empty():
		# Untouched catalog cards and isolated variants. No event
		# schedule or solution is ever sent to the companion.
		var source := "01-05"
		if journey in ["journey-rail","journey-blocked"]:
			source = "01-09"
		elif journey in ["stage-winch","stage-winch-stall"]:
			source = "07-02"
		elif journey in ["stage-rework","stage-rework-stall"]:
			source = "09-07"
		var card: PackedStringArray = host.hall.cards[source].duplicate()
		if journey in ["journey-reset","journey-short"]:
			card[0] = "00-07"
			card[3] = "5" if journey == "journey-reset" else "4"
			card[7] += ";整理:房间=0,铭牌=1:铭牌=1;*:步=2:铭牌=0"
		elif journey == "journey-blocked":
			card[0] = "00-08"
			card[7] += ";查看:站=1:站=1;*:步=2:验票=0"
		elif journey == "journey-stall":
			card[0] = "00-09"
			card[3] = "7"
			card[7] += ";*:步<3:铭牌=0"
		elif journey == "stage-winch-stall":
			card[0] = "00-10"
			card[3] = "7"
			card[7] += ";*:步<3:压闸=0"
		elif journey == "stage-rework-stall":
			card[0] = "00-11"
			card[3] = "7"
			card[7] += ";*:步=3:返工=2;*:步=4:返工=2"
		host.hall.world.begin(card,42)
		host.hall.refresh()
		player_hall = host.hall
	elif relearn.begins_with("review-"):
		# Three charges, two trims: every player reaches 12 on turn five.
		var budget := {"review-switch":"10","review-stay":"11"}
		var drift := ";*:步=6:力-1" if relearn == "review-drift" else ""
		host.hall.world.begin(PackedStringArray(["00-06","路线复核",
			"起跳时蓄力决定落点，四至四为平台，落空结束。",budget.get(relearn,"9"),
			"力=24,腾空=0,落点=0,落空=0","落点=4,腾空=1","落空=1",
			"蓄力:-:力+2;微调:-:力+1;起跳:-:腾空=1,落点=力;" +
			"*:腾空=1,落点<4:落空=1;*:腾空=1,落点>4:落空=1;*:腾空=0:力-4" + drift]),42)
		host.hall.refresh()
		player_hall = host.hall
	elif relearn.begins_with("route-"):
		# Two distinct settled changes. The two boundary trials are identical
		# until the player's sixth click, including the extra environmental drift.
		var edge := relearn in ["route-edge","route-cross"]
		var first := 15 if relearn in ["route-room","route-tight"] else 16
		var low := 6 if edge else 3
		host.hall.world.begin(PackedStringArray(["00-05","路线观察",
			"起跳时蓄力决定落点，%s为平台，落空结束。" % ("六至七" if edge else "三至四"),
			"10" if relearn == "route-tight" else "11",
			"力=%d,腾空=0,落点=0,落空=0" % first,
			"落点>%d,落点<%d,腾空=1" % [low-1,low+2],"落空=1",
			"蓄力:-:力+1;微调:-:力+2;起跳:-:腾空=1,落点=力;" +
			"*:腾空=1,落点<%d:落空=1;*:腾空=1,落点>%d:落空=1;" % [low,low+1] +
			"*:腾空=0:力-3" + (";*:步=6:力-1" if edge else "")]),42)
		host.hall.refresh()
		player_hall = host.hall
	elif not relearn.is_empty():
		# Same initial gauges, seed, labels and clicks. Only the environment differs.
		var event := {
			"relearn-spike":"*:步=3:力-1",
			"relearn-shift":"*:步>2:力-1",
			"relearn-wave":"*:步=3:力-1;*:步=5:力-1;*:步=7:力-1"
		}
		host.hall.world.begin(PackedStringArray(["00-04","力度观察",
			"起跳时蓄力决定落点，三至四为平台，落空结束。","14",
			"力=16,腾空=0,落点=0,落空=0","落点>2,落点<5,腾空=1","落空=1",
			"蓄力:-:力+1;微调:力>0:力-1;起跳:-:腾空=1,落点=力;*:腾空=1,落点<3:落空=1;*:腾空=1,落点>4:落空=1;" + event[relearn]]),42)
		host.hall.refresh()
		player_hall = host.hall
	if estimate:
		# Two measured ingredients. A one-off event changes just the pigment
		# on turn five, after the player has seen the conditional projection.
		host.hall.world.begin(PackedStringArray(["00-03","配比观察",
			"染料浓度是色素与水的比例，订单需要五份水配八份色素。","9",
			"水=0,色素=0,封缸=0","水=5,色素=8,封缸=1","-",
			"底液:-:水+1,色素+1;浓浆:-:色素+1;封缸:-:封缸=1;*:步=5:色素+1"]),42)
		host.hall.refresh()
		player_hall = host.hall
	if replan:
		# Only this isolated test scene has two interrupted transfers.
		# The Agent receives the objective, buttons and settled gauges only.
		host.hall.world.begin(PackedStringArray(["00-02","调度观察",
			"左右仓库存为九和一。小车每次从左仓最多运两箱，实现两仓均衡。","6",
			"左=9,右=1","左=5,右=5","-",
			"运二:左>1:左-2,右+2;运一:左>0:左-1,右+1;退一:右>0:左+1,右-1;*:步<3,右=3:左+2,右-2"]),42)
		host.hall.refresh()
		player_hall = host.hall
	if OS.get_environment("MOT_TEST_STEPS") == "1":
		# Independent author fixture: either button adds two. The environment
		# consumes one, then two from turn three. Only the settled state is public.
		host.hall.world.begin(PackedStringArray(["00-01","整拍观察","给储罐补水。","8",
			"水=2","水>8","-","进水:-:水+2;加水:-:水+2;*:-:水-1;*:步>2:水-1"]),42)
		host.hall.refresh()
		player_hall = host.hall
	host.add_child(self)
	host.connection.sdk.ai_chat_delivered.connect(func(audience,text):
		if audience=="player_only" and host.companion_line.is_visible_in_tree() and host.companion_line.text==text:
			if text=="这局先歇一下也好。":
				print("PACE_LOSS_LABEL ",text))

func _process(_dt:float)->void:
	if player_hall != null and player_hall.world.turn > observed_turn:
		var obs: Dictionary = player_hall.snapshot_world()
		observed_turn = obs.turn
		if player_hall.info.is_visible_in_tree() and player_hall.info.text.contains("刚才按了「%s」" % obs.player_step.choice):
			var labels := []
			for gauge in player_hall.gauges.get_children():
				if gauge.is_visible_in_tree():
					labels.append(gauge.text)
			if (replan or estimate or not relearn.is_empty() or not journey.is_empty()) and player_hall.info.text.contains(obs.objective) and \
					obs.state.keys().all(func(k): return "%s　%s" % [k,obs.state[k]] in labels):
				print("GOAL_UI ", JSON.stringify({"turn":obs.turn,"button":obs.player_step.choice,"state":obs.state}))
			elif not replan and not estimate and relearn.is_empty() and "水　%s" % obs.state["水"] in labels:
				print("STEP_UI ", JSON.stringify({"turn":obs.turn,"button":obs.player_step.choice,"water":obs.state["水"]}))
	var scene:=get_tree().current_scene
	if not scene:return
	var s:=scene.find_child("PaceStatus",true,false) as Label
	var a:=scene.find_child("PaceReply",true,false) as Label
	if not s or not a or not s.is_visible_in_tree() or not a.is_visible_in_tree():return
	var state:=JSON.stringify({"mode":s.text,"reply":a.text})
	if asked_at>=0 and a.text!="" and a.text!="我看看这一步……":
		print("PACE_ASK_MS ",Time.get_ticks_msec()-asked_at)
		asked_at=-1
	if previous!=state:
		previous=state
		var f:=FileAccess.open("res://pace-%s-%d.json"%[OS.get_environment("MOT_TEST_ROUND"),updates],FileAccess.WRITE)
		f.store_string(state)
		f.close()
		updates+=1
	var path:="res://pace-click-%s-%d"%[OS.get_environment("MOT_TEST_ROUND"),index]
	if FileAccess.file_exists(path):
		var command:=FileAccess.get_file_as_string(path)
		var b:=scene.find_child("Pace"+("Ask" if command=="AskReorder" else command),true,false) as Button
		if b and b.is_visible_in_tree() and not b.disabled:
			index+=1
			b.pressed.emit()
			if command in ["Ask","AskReorder"] and b.disabled and a.text=="我看看这一步……":
				asked_at=Time.get_ticks_msec()
				b.pressed.emit() # disabled handler must not start another request
				print("PACE_BUSY")
				if command=="AskReorder":
					var tray:Node=b.get_parent().get_parent().bridge.hall.tray
					var first:=tray.get_child(0)
					tray.move_child(first,-1)
					tray.move_child(first,0) # preserve synthetic player's subsequent choice
