extends SceneTree

class QuietGame extends "res://scripts/cube_scene.gd":
	func _ready() -> void:
		pass

class CaptureSdk extends G2AOriginSDK:
	var sent: Array[Dictionary] = []
	func _ready() -> void:
		pass
	func _post_to_hub(operation: String, payload: Dictionary) -> void:
		sent.append({"operation": operation, "payload": payload.duplicate(true)})

var checks := 0
var failed := false

func _initialize() -> void:
	call_deferred("_run")

func check(condition: bool, message: String) -> void:
	checks += 1
	if not condition:
		failed = true
		push_error(message)

func _run() -> void:
	var game := QuietGame.new()
	game.connection.sdk.free()
	var sdk := CaptureSdk.new()
	game.connection.sdk = sdk
	game.origin_sdk = sdk
	root.add_child(game)
	game.world.load_level(1)
	game._ai_mode = true
	sdk.bind_actor_subject("player", game)
	sdk.bind_state_module("cube", game.snapshot_world, game.active_methods)
	sdk.register_capability({
		"method_id": "#30", "permitted_actors": ["player"], "sustained": true,
		"params_schema": G2AOriginSDK.schema_builder().string_enum("move", game.World.MOVES).build(),
	}, game.effect_turn)
	sdk.flush_full_sync()
	sdk.sent.clear()
	var initial: Dictionary = game.snapshot_world()
	game.emergency_stop()
	check(game.snapshot_world() == initial, "Idle emergency stop does not alter cube")
	check(sdk.sent.size() == 2 and sdk.sent[0]["operation"] == "origin.player_event" and sdk.sent[0]["payload"].get("kind") == "emergency_stop" and sdk.sent[1]["operation"] == "origin.sync", "Idle stop retains event then adds revocation sync")
	var idle_sync: Dictionary = sdk.sent.back()["payload"] if not sdk.sent.is_empty() else {}
	check(idle_sync.get("mode") == "delta" and idle_sync.get("significant_event") == false, "Idle stop is a quiet delta")
	check(idle_sync.get("state_brief", {}).get("cube") == initial and idle_sync.get("settled_executions", []).is_empty(), "Idle stop retains exact world without invented settlement")
	var idle_grants: Array = idle_sync.get("upserted_methods", [])
	check(idle_grants.size() == 1 and idle_grants[0].get("method_id") == "#30" and idle_grants[0].get("readiness") == "staged", "Idle stop projects staged capability to Hub")
	game._ai_mode = true
	sdk.flush_dirty_sync(false)
	sdk.sent.clear()
	var request := {
		"slot_id": sdk.slot_id, "epoch": sdk.current_epoch, "kind": "invoke",
		"execution_id": "cancelled-cube-step", "method_id": "#30", "actor": "player", "args": {"move": "R'"},
	}
	check(sdk.handle_origin_execute(request)["state"] == "executing", "Turn is sustained")
	check(not game.manual_turn("U"), "AI excludes manual input")
	check(game.effect_turn("player", null, {"move": "U"}, "racing")["state"] == "failed", "No concurrent turn")
	game.emergency_stop()
	check(sdk.sent.size() == 2 and sdk.sent[0]["operation"] == "origin.sync" and sdk.sent[1]["operation"] == "origin.player_event", "Active stop preserves cancellation sync before event without duplicate sync")
	var cancellation_sync: Dictionary = sdk.sent[0]["payload"] if not sdk.sent.is_empty() else {}
	var cancelled: Array = cancellation_sync.get("settled_executions", [])
	check(cancelled.size() == 1 and cancelled[0].get("state") == "cancelled" and cancellation_sync.get("significant_event") == false, "Active stop retains quiet cancellation settlement")
	await create_timer(0.18).timeout
	check(game.snapshot_world() == initial and not game._turning, "Emergency stop cancels late timer")
	request["execution_id"] = "after-stop"
	check(sdk.handle_origin_execute(request)["state"] == "failed", "Stop rejects new AI turn")
	check(game.manual_turn("U") and game.world.moves == 1, "Manual takeover works")
	# Settle the prior immediate-failure deferred sync before starting a new fixture.
	await process_frame
	game.world.load_level(1)
	game._ai_mode = true
	sdk.flush_full_sync()
	sdk.sent.clear()
	request["execution_id"] = "successful-cube-step"
	check(sdk.handle_origin_execute(request)["state"] == "executing", "New turn starts")
	await create_timer(0.18).timeout
	check(game.world.solved and game.world.moves == 1, "Real last face turn solves")
	check(not game._ai_mode and game.active_methods()[0]["readiness"] == "staged", "Solved releases AI")
	check(sdk.sent.size() == 1 and sdk.sent[0]["operation"] == "origin.sync", "One settlement sync")
	var payload: Dictionary = sdk.sent[0]["payload"] if not sdk.sent.is_empty() else {}
	check(payload.get("mode") == "delta" and payload.get("significant_event") == false, "Quiet delta")
	check(payload.get("state_brief", {}).get("cube", {}).get("solved") == true, "Settlement carries actual solved state")
	var settlements: Array = payload.get("settled_executions", [])
	check(settlements.size() == 1 and settlements[0].get("state") == "succeeded", "Execution succeeded")
	check(sdk.handle_origin_execute(request)["state"] == "succeeded" and game.world.moves == 1, "Retry does not turn twice")
	game.world.load_level(1)
	game._ai_mode = true
	request["execution_id"] = "shutdown-cube-step"
	check(sdk.handle_origin_execute(request)["state"] == "executing", "Shutdown fixture starts")
	game._shutting_down = true
	await create_timer(0.18).timeout
	check(game.world.moves == 0, "Shutdown fence prevents late effects")
	sdk.free()
	game.connection.listener.free()
	game.connection.free()
	game.free()
	print("G2A_CUBE_EXECUTION_REGRESSIONS: ", checks, " checks; ", "FAIL" if failed else "PASS")
	quit(1 if failed else 0)
