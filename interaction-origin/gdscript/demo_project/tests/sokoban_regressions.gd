extends SceneTree

const World = preload("res://scripts/sokoban_world.gd")

class QuietGame extends "res://scripts/sokoban_scene.gd":
	func _ready() -> void:
		pass

class CaptureSdk extends G2AOriginSDK:
	var sent: Array[Dictionary] = []
	func _ready() -> void:
		pass
	func _post_to_hub(operation: String, payload: Dictionary) -> void:
		sent.append({"operation": operation, "payload": payload.duplicate(true)})

var _checks := 0
var _failed := false

func _initialize() -> void:
	call_deferred("_run")

func _check(condition: bool, message: String) -> void:
	_checks += 1
	if not condition:
		_failed = true
		printerr("FAIL: " + message)

func _run() -> void:
	var world := World.new()
	_check(world.load_level(1), "Level A did not load")
	_check(world.snapshot()["board"] == World.LEVELS[0], "Level A ASCII changed on load")
	_check(world.snapshot()["format"] == "sokoban/ascii-v1", "Wrong board format")
	var initial := world.snapshot()
	_check(not world.move("down")["ok"] and world.snapshot() == initial, "Wall collision changed world or counters")
	_check(not world.move("diagonal")["ok"], "Invalid direction was accepted")
	_check(world.move("up")["ok"] and world.moves == 1 and world.pushes == 0, "Walking counted as a push")
	_check(world.move("up")["ok"] and world.moves == 2 and world.pushes == 1, "Single box push failed")
	_check(world.snapshot()["board"][1].substr(3, 1) == "*", "Box on goal was not encoded as *")
	_check(not world.won, "One of two boxes incorrectly completed level")
	_check(world.load_level(2) and world.snapshot()["board"] == World.LEVELS[1], "Level B load mismatch")
	_check(world.moves == 0 and world.pushes == 0, "Loading a level retained counters")
	_check(world.load_board(["######", "#@$$.#", "# .  #", "######"]), "Double-box fixture invalid")
	initial = world.snapshot()
	_check(not world.move("right")["ok"] and world.snapshot() == initial, "Pushed two boxes at once")
	_check(world.load_board(["#####", "#@$##", "# . #", "#####"]), "Blocked-box fixture invalid")
	_check(not world.move("right")["ok"], "Pushed a box into a wall")
	_check(world.load_board(["#####", "#@$.#", "#####"]), "Victory fixture invalid")
	_check(world.move("right")["ok"] and world.won and world.pushes == 1, "Goal completion not detected")
	_check(world.snapshot()["board"][1] == "# @*#", "Final board encoding mismatch")
	_check(not world.move("left")["ok"], "Movement continued after victory")
	_check(world.load_board(["######", "# $ .#", "# @  #", "######"]), "No-pull fixture invalid")
	_check(world.move("left")["ok"] and world.boxes.has(Vector2i(2, 1)), "Walking pulled a nearby box")
	_check(world.load_board(["#####", "#+$.#", "# . #", "#####"]) == false, "Mismatched boxes/goals accepted")
	_check(world.load_board(["#####", "#+$.#", "#####"]) == false, "Extra goal was ignored")
	_check(world.load_board(["#####", "#+$ #", "#####"]) and world.snapshot()["board"][1] == "#+$ #", "Player on goal was not encoded as +")
	await _test_remote_cancellation()
	print("GODOT_SOKOBAN_REGRESSIONS: ", _checks, " checks; ", "FAIL" if _failed else "PASS")
	quit(1 if _failed else 0)

func _test_remote_cancellation() -> void:
	var game := QuietGame.new()
	game.connection.sdk.free()
	var sdk := CaptureSdk.new()
	game.connection.sdk = sdk
	game.origin_sdk = sdk
	root.add_child(game)
	game.world.load_level(1)
	game._ai_mode = true
	sdk.bind_actor_subject("player", game)
	sdk.bind_state_module("sokoban", game.snapshot_world, game.active_methods)
	sdk.register_capability({
		"method_id": "#20", "permitted_actors": ["player"], "sustained": true,
		"params_schema": G2AOriginSDK.schema_builder().string_enum("direction", ["up", "down", "left", "right"]).build(),
	}, game.effect_move)
	sdk.flush_full_sync()
	sdk.sent.clear()
	var idle_world := game.snapshot_world()
	game.emergency_stop()
	_check(game.snapshot_world() == idle_world, "Idle emergency stop changed Sokoban world")
	_check(sdk.sent.size() == 2 and sdk.sent[0]["operation"] == "origin.player_event" and sdk.sent[0]["payload"].get("kind") == "emergency_stop" and sdk.sent[1]["operation"] == "origin.sync", "Idle stop did not preserve event then synchronize revocation")
	var idle_sync: Dictionary = sdk.sent.back()["payload"] if not sdk.sent.is_empty() else {}
	_check(idle_sync.get("mode") == "delta" and idle_sync.get("significant_event") == false, "Idle stop was not quiet")
	_check(idle_sync.get("state_brief", {}).get("sokoban") == idle_world and idle_sync.get("settled_executions", []).is_empty(), "Idle stop changed world or invented settlements")
	var idle_grants: Array = idle_sync.get("upserted_methods", [])
	_check(idle_grants.size() == 1 and idle_grants[0].get("method_id") == "#20" and idle_grants[0].get("readiness") == "staged", "Idle stop did not project staged capability")
	game._ai_mode = true
	sdk.flush_dirty_sync(false)
	sdk.sent.clear()
	var request := {
		"slot_id": sdk.slot_id, "epoch": sdk.current_epoch, "kind": "invoke",
		"execution_id": "cancelled-step", "method_id": "#20", "actor": "player", "args": {"direction": "up"},
	}
	_check(sdk.handle_origin_execute(request)["state"] == "executing", "Remote move was not sustained")
	_check(not game.manual_move("left"), "Manual movement raced an active Agent")
	game.emergency_stop()
	_check(sdk.sent.size() == 2 and sdk.sent[0]["operation"] == "origin.sync" and sdk.sent[1]["operation"] == "origin.player_event", "Active stop changed cancellation/event order or emitted duplicate sync")
	var cancellation_sync: Dictionary = sdk.sent[0]["payload"] if not sdk.sent.is_empty() else {}
	var cancelled: Array = cancellation_sync.get("settled_executions", [])
	_check(cancelled.size() == 1 and cancelled[0].get("state") == "cancelled" and cancellation_sync.get("significant_event") == false, "Active stop lost quiet cancellation settlement")
	await create_timer(0.15).timeout
	_check(game.world.moves == 0 and not game._moving, "Cancelled timer modified world")
	game._ai_mode = true
	sdk.flush_dirty_sync(false)
	sdk.sent.clear()
	request["execution_id"] = "successful-step"
	_check(sdk.handle_origin_execute(request)["state"] == "executing", "Second remote move did not start")
	await create_timer(0.15).timeout
	_check(game.world.moves == 1 and game.world.player == Vector2i(3, 3), "Remote movement did not apply exactly once")
	_check(sdk.sent.size() == 1 and sdk.sent[0]["operation"] == "origin.sync", "Remote step sent extra events")
	var payload: Dictionary = sdk.sent[0]["payload"] if not sdk.sent.is_empty() else {}
	_check(payload.get("mode") == "delta" and payload.get("significant_event") == false, "Remote step was not a quiet delta")
	_check(payload.get("state_brief", {}).get("sokoban", {}).get("moves") == 1, "Settlement did not contain post-move world")
	var settlements: Array = payload.get("settled_executions", [])
	_check(settlements.size() == 1 and settlements[0].get("state") == "succeeded", "Remote step lacked real success settlement")
	game.emergency_stop()
	request["execution_id"] = "after-stop"
	_check(sdk.handle_origin_execute(request)["state"] == "failed", "New remote move executed after local emergency stop")
	_check(game.manual_move("left"), "Manual takeover stayed locked after local stop")
	await process_frame
	_check(game.world.load_board(["#####", "#@$.#", "#####"]), "Remote victory fixture invalid")
	game._ai_mode = true
	sdk.flush_full_sync()
	sdk.sent.clear()
	request["execution_id"] = "winning-step"
	request["args"] = {"direction": "right"}
	_check(sdk.handle_origin_execute(request)["state"] == "executing", "Winning remote move did not start")
	await create_timer(0.15).timeout
	_check(game.world.won and not game._ai_mode and game.active_methods()[0]["readiness"] == "staged", "Win did not release Agent control")
	_check(sdk.sent.size() == 1 and sdk.sent[0]["payload"].get("mode") == "delta" and sdk.sent[0]["payload"].get("significant_event") == false, "Win emitted extra or significant sync")
	var winning_sync: Dictionary = sdk.sent[0]["payload"] if not sdk.sent.is_empty() else {}
	var winning_settlements: Array = winning_sync.get("settled_executions", [])
	_check(winning_sync.get("state_brief", {}).get("sokoban", {}).get("won") == true and winning_settlements.size() == 1 and winning_settlements[0].get("state") == "succeeded", "Win did not settle the actual final world")
	sdk.free()
	game.connection.listener.free()
	game.connection.free()
	game.free()
