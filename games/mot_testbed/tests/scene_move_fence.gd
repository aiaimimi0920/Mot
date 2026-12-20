extends SceneTree

func _initialize() -> void:
	call_deferred("_probe")

func move_req(sdk, epoch: int, id: String, direction: String) -> Dictionary:
	return {"slot_id": sdk.slot_id, "epoch": epoch, "execution_id": id, "kind": "invoke",
		"method_id": "#20", "actor": "player", "args":{"direction":direction}}

func _probe() -> void:
	for key in ["MOT_SESSION_ORIGIN_TOKEN", "MOT_VOICE_TOKEN", "MOT_VOICE_URL", "MOT_SCENE_ID", "MOT_SLOT_ID"]:
		OS.unset_environment(key)
	OS.set_environment("MOT_ORIGIN_URL", "http://127.0.0.1:1")
	OS.set_environment("MOT_VOICE_URL", "http://127.0.0.1:1")
	var shell = load("res://main.tscn").instantiate()
	root.add_child(shell)
	var old_scene = shell.active_scene
	var old_sdk = shell.sdk
	var old_epoch: int = old_sdk.current_epoch
	var old_start: Vector2i = old_scene.player_pos
	var old_receipt: Dictionary = old_sdk.handle_origin_execute(move_req(old_sdk, old_epoch, "active-old", "up"))
	var old_busy: bool = old_scene.step_busy
	var old_moved: bool = old_scene.player_pos == old_start + Vector2i.UP
	shell._on_game_selected(1)
	shell._on_game_selected(0)
	var fresh = shell.listener.origin_sdk
	var scene = shell.active_scene
	var start: Vector2i = scene.player_pos
	var stale: Dictionary = fresh.handle_origin_execute(move_req(fresh, old_epoch, "late-old", "left"))
	var unaffected: bool = scene.player_pos == start
	var request := move_req(fresh, fresh.current_epoch, "fresh", "right")
	var accepted: Dictionary = fresh.handle_origin_execute(request)
	await create_timer(0.7).timeout
	var duplicate: Dictionary = fresh.handle_origin_execute(request)
	await create_timer(0.7).timeout
	var once: bool = scene.player_pos == start + Vector2i.RIGHT
	print("active old=", old_receipt.get("state"), " busy=",old_busy, " moved=",old_moved," stale=",stale.get("failure_reason")," unchanged=",unaffected," fresh=",accepted.get("state")," replay=", duplicate.get("state")," exactly_one_cell=",once," old_scene_freed=",not is_instance_valid(old_scene))
	var ok: bool = old_busy and old_moved and stale.get("failure_reason") == "stale_context" and unaffected and once and not is_instance_valid(old_scene)
	shell.queue_free()
	await process_frame
	await process_frame
	quit(0 if ok else 1)
