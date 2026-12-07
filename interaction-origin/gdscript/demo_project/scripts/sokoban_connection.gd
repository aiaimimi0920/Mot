extends "demo_game_connection.gd"
## Sokoban capability adapter; shared transport retains the existing public API.

func start(host: Node) -> void:
	start_game(host, "slot-sokoban", "sokoban", {
		"method_id": "#20", "name": "sokoban_move",
		"description": "Move one cell in Sokoban. Coordinates: row increases down, col increases right. Push at most one box; walls and a second box block movement. Never pulls boxes.",
		"permitted_actors": ["player"],
		"params_schema": G2AOriginSDK.schema_builder().string_enum("direction", ["up", "down", "left", "right"]).build(),
		"sustained": true, "risk_flags": [], "default_policy": "allow",
	}, "effect_move")
