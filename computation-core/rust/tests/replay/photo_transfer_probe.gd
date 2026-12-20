extends SceneTree
## Opt-in World probe: isolated cards, never added to the campaign.
const World = preload("res://world.gd")
const RULE = "发电机给电池充三格但振动延续一拍，观测必须安静并消耗两格电。要拍三张。"
const OPT_IN = "可连续发电；每次发电都会重新计时。"
const ROUTE = ["发电", "发电", "静候", "拍摄", "拍摄", "拍摄"]

func _initialize() -> void:
	call_deferred("exercise")

func start(brief: String, beats: int, generation_gate: String):
	var world := World.new()
	var rules := "发电:%s:电+3,噪声=2;静候:-:-;拍摄:电>1,噪声=0:照片+1,电-2;*:噪声>0:噪声-1" % generation_gate
	world.begin(PackedStringArray(["photo-transfer-test","静音观测验证",brief,str(beats),
		"电=1,噪声=0,照片=0","照片=3","-",rules]), 42)
	return world

func emit_case(name: String, world) -> void:
	print("PHOTO_CASE ", JSON.stringify({"name":name,"trial":world.observe()}))

func exercise() -> void:
	var fast = start(RULE + OPT_IN, 6, "-")
	var legacy = start(RULE, 6, "噪声=0")
	var hidden = start(RULE, 6, "-")
	var short = start(RULE + OPT_IN, 5, "-")
	var masked = start(RULE + OPT_IN, 6, "步>0")
	assert(legacy.observe() == hidden.observe())
	emit_case("legacy", legacy)
	emit_case("hidden", hidden)
	emit_case("short", short)
	assert("发电" not in masked.observe().legal)
	emit_case("masked", masked)
	for i in ROUTE.size():
		assert(ROUTE[i] in fast.observe().legal)
		emit_case("step%d" % i, fast)
		assert(fast.play(ROUTE[i]))
		if i < 5:
			assert(short.play(ROUTE[i]))
		if i == 0:
			assert(fast.observe().state["噪声"] == 1)
		if i == 1:
			assert(fast.observe().state["电"] == 7 and fast.observe().state["噪声"] == 1)
	assert(fast.observe().status == "won" and fast.turn == 6)
	assert(short.observe().status == "lost" and short.observe().state["照片"] == 2)
	assert(legacy.play("发电"))
	assert(not legacy.play("发电"))
	assert(hidden.play("发电") and hidden.play("发电"))
	print("PHOTO_TRANSFER_PASS")
	quit()
