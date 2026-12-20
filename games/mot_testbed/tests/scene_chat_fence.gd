extends SceneTree
## Offline: use isolated user data, --headless --script res://tests/scene_chat_fence.gd.

var heard: Array[String] = []

func _initialize() -> void:
	call_deferred("_probe")

func _request(slot: String, epoch: int, id: String, message: String) -> Dictionary:
	return {"slot_id": slot, "epoch": epoch, "execution_id": id, "kind": "deliver_chat",
		"args":{"audience":"player_only", "text":message, "ai_provenance":true}}

func _probe() -> void:
	for key in ["MOT_SESSION_ORIGIN_TOKEN", "MOT_VOICE_TOKEN", "MOT_VOICE_URL", "MOT_SCENE_ID", "MOT_SLOT_ID"]:
		OS.unset_environment(key)
	OS.set_environment("MOT_ORIGIN_URL", "http://127.0.0.1:1")
	OS.set_environment("MOT_VOICE_URL", "http://127.0.0.1:1")
	var shell = load("res://main.tscn").instantiate()
	root.add_child(shell)
	var a = shell.sdk
	var epoch: int = a.current_epoch
	var slot: String = a.slot_id
	shell._on_game_selected(1)
	shell._on_game_selected(0)
	var fresh = shell.listener.origin_sdk
	fresh.ai_chat_delivered.connect(func(_audience: String, message: String): heard.append(message))
	var stale: Dictionary = fresh.handle_origin_execute(_request(slot, epoch, "old-a", "⚡ obsolete"))
	var current := _request(slot, fresh.current_epoch, "current-a", "⚡ current")
	var accepted: Dictionary = fresh.handle_origin_execute(current)
	var duplicate: Dictionary = fresh.handle_origin_execute(current)
	print("stale=", stale.get("failure_reason"), " fresh=", accepted.get("state"), " duplicate=", duplicate.get("state"), " signals=", heard)
	var ok: bool = stale.get("failure_reason") == "stale_context" and accepted.get("state") == "succeeded" and duplicate == accepted and heard == ["⚡ current"]
	shell.queue_free()
	await process_frame
	await process_frame
	quit(0 if ok else 1)
