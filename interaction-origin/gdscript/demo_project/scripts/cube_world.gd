extends RefCounted
## A physical 3x3 cube: 54 stickers moved by integer quarter rotations.
## No solver, solution history, reset action, or privileged completion operation.

const FACES: Array[String] = ["U", "R", "F", "D", "L", "B"]
const MOVES: Array[String] = [
	"U", "U'", "U2", "R", "R'", "R2", "F", "F'", "F2",
	"D", "D'", "D2", "L", "L'", "L2", "B", "B'", "B2",
]
const NORMALS := {
	"U": Vector3i(0, 1, 0), "R": Vector3i(1, 0, 0), "F": Vector3i(0, 0, 1),
	"D": Vector3i(0, -1, 0), "L": Vector3i(-1, 0, 0), "B": Vector3i(0, 0, -1),
}
const RIGHT := {
	"U": Vector3i(1, 0, 0), "R": Vector3i(0, 0, -1), "F": Vector3i(1, 0, 0),
	"D": Vector3i(1, 0, 0), "L": Vector3i(0, 0, 1), "B": Vector3i(-1, 0, 0),
}
const DOWN := {
	"U": Vector3i(0, 0, 1), "R": Vector3i(0, -1, 0), "F": Vector3i(0, -1, 0),
	"D": Vector3i(0, 0, -1), "L": Vector3i(0, -1, 0), "B": Vector3i(0, -1, 0),
}
## Local initialization only. These sequences never appear in projected state.
const LEVELS := [
	["R"],
	["R", "U", "F2", "L'"],
	["D2", "R", "F'", "U2", "L", "B2", "D'", "F", "R2", "B'",
	 "U", "L2", "D", "R'", "F2", "U'", "B", "L'", "D2", "R2"],
]

var _stickers: Array[Dictionary] = []
var moves := 0
var solved := true

func _init() -> void:
	_reset()

func _reset() -> void:
	_stickers.clear()
	for face in FACES:
		for row in range(3):
			for col in range(3):
				_stickers.append({
					"position": NORMALS[face] + RIGHT[face] * (col - 1) + DOWN[face] * (row - 1),
					"normal": NORMALS[face], "color": face,
				})
	moves = 0
	solved = true

func load_level(level: int) -> bool:
	if level < 1 or level > LEVELS.size():
		return false
	_reset()
	for move_name in LEVELS[level - 1]:
		_rotate(move_name)
	solved = _is_solved()
	return not solved

func turn_error(move_name: String) -> String:
	if move_name not in MOVES:
		return "invalid_turn"
	return ""

func turn(move_name: String) -> Dictionary:
	var error := turn_error(move_name)
	if error != "":
		return {"ok": false, "error": error}
	_rotate(move_name)
	moves += 1
	solved = _is_solved()
	return {"ok": true, "solved": solved}

func snapshot() -> Dictionary:
	return {"format": "rubik/facelets-v1", "faces": _faces(), "moves": moves, "solved": solved}

func _rotate(move_name: String) -> void:
	var normal: Vector3i = NORMALS[move_name.substr(0, 1)]
	var count := 2 if move_name.ends_with("2") else (3 if move_name.ends_with("'") else 1)
	for _quarter in range(count):
		for sticker in _stickers:
			if _dot(sticker["position"], normal) == 1:
				sticker["position"] = _clockwise(sticker["position"], normal)
				sticker["normal"] = _clockwise(sticker["normal"], normal)

func _faces() -> Dictionary:
	var result := {}
	for face in FACES:
		var cells: Array[String] = []
		cells.resize(9)
		cells.fill("")
		for sticker in _stickers:
			if sticker["normal"] == NORMALS[face]:
				var col := _dot(sticker["position"], RIGHT[face]) + 1
				var row := _dot(sticker["position"], DOWN[face]) + 1
				assert(cells[row * 3 + col] == "", "Cube sticker collision")
				cells[row * 3 + col] = sticker["color"]
		assert(not cells.has(""), "Missing cube sticker")
		result[face] = "".join(cells)
	return result

func _is_solved() -> bool:
	for sticker in _stickers:
		if sticker["normal"] != NORMALS[sticker["color"]]:
			return false
	return true

static func _dot(a: Vector3i, b: Vector3i) -> int:
	return a.x * b.x + a.y * b.y + a.z * b.z

static func _clockwise(value: Vector3i, axis: Vector3i) -> Vector3i:
	var cross := Vector3i(
		axis.y * value.z - axis.z * value.y,
		axis.z * value.x - axis.x * value.z,
		axis.x * value.y - axis.y * value.x,
	)
	return axis * _dot(axis, value) - cross
