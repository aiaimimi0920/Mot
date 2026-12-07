extends SceneTree
## Rule checks, not a planner. Test inverses never enter a live Agent request.

const World = preload("res://scripts/cube_world.gd")
var checks := 0
var failed := 0

func _initialize() -> void:
	call_deferred("_run")

func check(condition: bool, label: String) -> void:
	checks += 1
	if not condition:
		failed += 1
		push_error(label)

func _run() -> void:
	var world := World.new()
	var initial: Dictionary = world.snapshot()["faces"]
	check(world.solved, "New cube is solved")
	for face in World.FACES:
		check(initial[face] == face.repeat(9), "Solved colors " + face)
	for face in World.FACES:
		world = World.new()
		for _quarter in range(4):
			check(world.turn(face)["ok"], "Legal quarter turn")
		check(world.solved and world.snapshot()["faces"] == initial, "Four turns identity " + face)
		world.turn(face)
		world.turn(face + "'")
		check(world.solved, "Inverse identity " + face)
		world.turn(face + "2")
		world.turn(face + "2")
		check(world.solved, "Half-turn identity " + face)
	var before: Dictionary = world.snapshot()
	for invalid in ["", "X", "R3", "r", "RU", "solve", "R ", "U''"]:
		check(not world.turn(invalid)["ok"], "Reject " + invalid)
		check(world.snapshot() == before, "Invalid turn has no effect")
	world = World.new()
	world.turn("R")
	check(world.snapshot()["faces"] == {
		"U": "UUFUUFUUF", "R": "RRRRRRRRR", "F": "FFDFFDFFD",
		"D": "DDBDDBDDB", "L": "LLLLLLLLL", "B": "UBBUBBUBB",
	}, "Independent clockwise R color fixture")
	world = World.new()
	world.turn("F")
	check(world.snapshot()["faces"] == {
		"U": "UUUUUULLL", "R": "URRURRURR", "F": "FFFFFFFFF",
		"D": "RRRDDDDDD", "L": "LLDLLDLLD", "B": "BBBBBBBBB",
	}, "Independent clockwise F color fixture")
	world = World.new()
	for _repeat in range(6):
		for move_name in ["R", "U", "R'", "U'"]:
			world.turn(move_name)
	check(world.solved, "Six commutators restore cubies and orientations")
	for level in range(1, 4):
		world = World.new()
		check(world.load_level(level) and not world.solved and world.moves == 0, "Scramble " + str(level))
		var snapshot: Dictionary = world.snapshot()
		check(snapshot.keys().size() == 4 and not snapshot.has("scramble"), "No solution/history state")
		var detached: Dictionary = world.snapshot()
		detached["faces"]["U"] = "changed"
		check(world.snapshot() == snapshot, "Snapshot is detached")
		var scramble: Array = World.LEVELS[level - 1].duplicate()
		scramble.reverse()
		for move_name in scramble:
			world.turn(inverse(move_name))
		check(world.solved, "Initialization is a legal cube")
	check(not world.load_level(0) and not world.load_level(4), "Reject invalid level")
	# Independent Python verifier consumes these deterministic states, never a solution.
	world = World.new()
	var rng := RandomNumberGenerator.new()
	rng.seed = 20261127
	var trace: Array = []
	for _index in range(100):
		var move_name: String = World.MOVES[rng.randi_range(0, World.MOVES.size() - 1)]
		world.turn(move_name)
		var faces: Dictionary = world.snapshot()["faces"]
		for face in World.FACES:
			check(faces[face].substr(4, 1) == face, "Centers fixed")
			var count := 0
			for other in World.FACES:
				count += faces[other].count(face)
			check(count == 9, "Sticker colors conserved")
		trace.append({"move": move_name, "faces": faces})
	print("G2A_CUBE_RULE_TRACE: " + JSON.stringify(trace))
	print("G2A_CUBE_REGRESSIONS: " + JSON.stringify({"checks": checks, "failed": failed}))
	quit(1 if failed else 0)

func inverse(move_name: String) -> String:
	if move_name.ends_with("2"):
		return move_name
	if move_name.ends_with("'"):
		return move_name.substr(0, 1)
	return move_name + "'"
