extends SceneTree

var sdk := G2AOriginSDK.new()
var mode := OS.get_environment("MOT_CASE")
var url := OS.get_environment("MOT_LOOPBACK")
var tick := 0
var calls := 0
var ack_rev := 0
var failures := []
var acks := []
var phase := 0
var req := {"slot_id":"slot-test","epoch":1,"kind":"invoke","actor":"companion",
	"method_id":"#01","execution_id":"synthetic-hold","args":{}}

func _initialize():
	call_deferred("start")

func start():
	root.add_child(sdk)
	sdk.slot_id = "slot-test"
	sdk.hub_origin_url = url
	sdk.bind_actor_subject("companion", sdk)
	sdk.register_capability({"method_id":"#01","name":"hold","description":"synthetic",
		"permitted_actors":["companion"],"params_schema":{"type":"object","additionalProperties":false},
		"sustained":true,"risk_flags":[],"default_policy":"confirm"}, effect)
	sdk.bind_state_module("lab", func(): return {"tick":tick}, func(): return [])
	sdk.outbound_accepted.connect(accepted)
	sdk.outbound_failed.connect(failed)
	sdk.publish_capabilities_and_baseline("pull://origin.execute")

func effect(_actor, _subject, _args, _id):
	calls += 1
	return G2AOriginSDK.started_executing()

func accepted(op, _id, payload):
	if op != "origin.sync":
		return
	ack_rev = int(payload.rev)
	acks.append(ack_rev)
	var seen := int(payload.state_brief.lab.tick)
	if phase == 0 and seen == 0:
		phase = 1
		call_deferred("act")
	elif phase == 1 and seen == 2:
		# Recovery has already reached the receiver. Only now test the next delta.
		phase = 2
		call_deferred("probe")
	elif phase == 2 and seen == 3:
		phase = 3
		call_deferred("finish")

func act():
	if sdk.handle_origin_execute(req).get("state") != "executing":
		quit(3)
		return
	if mode == "start":
		# A detached real HTTPRequest cannot start. No invalid address or DNS.
		sdk.remove_child(sdk._http_worker)
	tick = 1
	sdk.complete_step(req.execution_id, true, {"held":true})
	tick = 2
	sdk.notify_module_changed("lab", true)
	if mode == "start":
		sdk.add_child(sdk._http_worker)
	# No more flushes, actions or user input until tick 2 has actually been accepted.

func failed(op, _id, payload, code, result):
	var row := {"op":op,"mode":payload.get("mode"),"code":code,"result":result,"ack":ack_rev,"tick":tick}
	failures.append(row)
	print("FAILED_FRAME ", JSON.stringify(row))

func probe():
	tick = 3
	sdk.notify_module_changed("lab", true)

func finish():
	var cached := sdk.handle_origin_execute(req)
	print("DELIVERY ", JSON.stringify({"calls":calls,"cached":cached,"acks":acks,
		"failures":failures,"worker_timeout":sdk._http_worker.timeout,
		"engine":Engine.get_version_info().string}))
	sdk.sync_enabled = false
	quit(0)
