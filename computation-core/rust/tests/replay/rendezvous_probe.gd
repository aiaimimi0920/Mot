extends SceneTree
const World = preload("res://world.gd")

func _initialize() -> void:
	call_deferred("exercise")

func emit_case(world) -> void:
	print("RENDEZVOUS_CASE ", JSON.stringify(world.observe()))

func exercise() -> void:
	var world := World.new()
	world.begin(World.catalog()["07-08"], 42)
	emit_case(world)
	assert(world.play("备电"))
	var after := world.observe()
	assert(after.state["备电"] == 2 and after.state["机位"] == 1)
	emit_case(world)
	assert(world.play("等待"))
	assert(world.observe().state["机位"] == 2 and "换电" in world.observe().legal)
	emit_case(world)
	assert(world.play("换电"))
	assert(world.play("等待"))
	assert(world.observe().status == "won")
	var missed := World.new()
	missed.begin(World.catalog()["07-08"], 42)
	for action in ["备电", "等待", "等待", "等待"]:
		assert(missed.play(action))
	assert(missed.observe().status == "lost")
	print("RENDEZVOUS_PASS")
	quit()
