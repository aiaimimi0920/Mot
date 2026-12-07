extends Node
const Connection = preload("demo_game_connection.gd")
var connection := Connection.new()
var hall: Node

func start(host: Node) -> void:
	hall = host
	add_child(connection)
	connection.state_changed.connect(func():
		if connection.is_ready:
			print("TRIAL_READY"))
	connection.start_game(self, "slot-field-trials", "trial", {
		"method_id": "#40", "name": "trial_action", "description": "Choose one action from the current public legal list.",
		"permitted_actors": ["player"], "params_schema": G2AOriginSDK.schema_builder().string_field("choice", true, 1, 64).build(),
		"sustained": false, "risk_flags": [], "default_policy": "allow"}, "effect")

func snapshot_world() -> Dictionary:
	return hall.world.observe()

func active_methods() -> Array:
	return [{"method_id":"#40", "actor":"player", "targets":[],
		"readiness":"ready" if hall.world.status == "playing" else "staged"}]

func changed() -> void:
	connection.sdk.notify_module_changed("trial", true)

func effect(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if not connection.is_ready or not hall.act(args.get("choice","")):
		return G2AOriginSDK.immediate_failed("not_legal")
	changed()
	print("TRIAL_EFFECT ", JSON.stringify({"execution_id":execution_id,"world":snapshot_world()}))
	return G2AOriginSDK.immediate_succeeded({"turn":hall.world.turn})

func _process(_delta: float) -> void:
	if not connection.closing and FileAccess.file_exists("res://stop.fixture"):
		connection.shutdown()
