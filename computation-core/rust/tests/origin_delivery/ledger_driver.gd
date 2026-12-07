extends SceneTree

var sdk := G2AOriginSDK.new()
var listener := G2ALoopbackServer.new()
var calls := 0
var eid := ""

func _initialize():
	call_deferred("start")

func start():
	root.add_child(sdk)
	sdk.slot_id = "slot-receipt-lab"
	sdk.hub_origin_url = OS.get_environment("MOT_FIXTURE_ORIGIN")
	sdk.origin_token = OS.get_environment("MOT_FIXTURE_TOKEN")
	listener.origin_sdk = sdk
	listener.shared_token = sdk.origin_token
	root.add_child(listener)
	var endpoint := listener.start_listener()
	if endpoint.is_empty():
		quit(3)
		return
	sdk.bind_actor_subject("companion", sdk)
	sdk.register_capability({"method_id":"#01","name":"hold","description":"local synthetic hold",
		"permitted_actors":["companion"],"params_schema":{"type":"object","additionalProperties":false},
		"sustained":true,"risk_flags":[],"default_policy":"allow"}, effect)
	sdk.bind_state_module("lab", func(): return {"calls":calls}, func(): return [
		{"method_id":"#01","actor":"companion","readiness":"ready","targets":[]}])
	sdk.outbound_accepted.connect(accepted)
	sdk.outbound_failed.connect(func(op, _rid, _p, status, result):
		print("LAB ", JSON.stringify({"event":"failed","op":op,"status":status,"result":result})))
	sdk.publish_capabilities_and_baseline(endpoint)

func accepted(op, _rid, p):
	if op == "origin.sync" and eid.is_empty() and p.mode == "full":
		sdk.report_player_presence(true, 1)
	if op == "origin.player_event" and p.get("online") == true:
		print("LAB ", JSON.stringify({"event":"ready","engine":Engine.get_version_info().string}))
	if op == "origin.sync" and not p.settled_executions.is_empty():
		print("LAB ", JSON.stringify({"event":"settlement_ack","id":eid,"calls":calls}))

func effect(_actor, _subject, _args, id):
	calls += 1
	eid = id
	print("LAB ", JSON.stringify({"event":"invoke","id":id,"calls":calls}))
	if OS.get_environment("MOT_HOLD_OPEN") == "1":
		return G2AOriginSDK.started_executing()
	create_timer(0.9).timeout.connect(func():
		print("LAB ", JSON.stringify({"event":"settle","id":id,"calls":calls}))
		sdk.complete_step(id, true, {"held":true}))
	return G2AOriginSDK.started_executing()

func _process(_delta):
	if FileAccess.file_exists(OS.get_environment("MOT_STOP_FILE")):
		print("LAB ", JSON.stringify({"event":"final_count","calls":calls,"id":eid}))
		listener.stop_listener()
		sdk.sync_enabled = false
		quit(0)
	return false
