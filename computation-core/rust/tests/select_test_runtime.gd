extends SceneTree
## Select the identity of a NEW explicit-loopback fixture before launching its Hub.
## Never change the runtime of an existing session or skip the real game lease.
const Lifecycle = preload("res://online/demo_lifecycle.gd")

func _initialize() -> void:
	var base := OS.get_environment("G2A_HUB_RUNTIME_FILE")
	for index in range(16):
		var candidate := base if index == 0 else "%s.%d" % [base, index]
		var port := Lifecycle.instance_lock_port(candidate, OS.get_environment("MOT_TEST_SLOT"))
		var probe := TCPServer.new()
		var err := probe.listen(port, "127.0.0.1")
		print("TRIAL_PORT index=", index, " port=", port, " bind=", error_string(err))
		if err != OK:
			continue
		probe.stop()
		print("TRIAL_RUNTIME_INDEX ", index)
		quit(0)
		return
	push_error("No bindable synthetic runtime lease port")
	quit(1)
