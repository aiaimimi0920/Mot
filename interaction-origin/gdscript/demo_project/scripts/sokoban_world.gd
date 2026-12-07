extends RefCounted
## Deterministic game rules only. No search, solver, or scripted completion.

const LEVELS := [
	["########", "#  . . #", "#  $ $ #", "#      #", "#  @   #", "########"],
	["########", "#      #", "# .$   #", "#   $ .#", "# @    #", "########"],
]
const DIRECTIONS := {
	"up": Vector2i(0, -1), "down": Vector2i(0, 1),
	"left": Vector2i(-1, 0), "right": Vector2i(1, 0),
}

var width := 0
var height := 0
var player := Vector2i.ZERO
var walls: Dictionary = {}
var goals: Dictionary = {}
var boxes: Dictionary = {}
var moves := 0
var pushes := 0
var won := false

func load_level(level: int) -> bool:
	if level < 1 or level > LEVELS.size():
		return false
	return load_board(LEVELS[level - 1])

func load_board(rows: Array) -> bool:
	if rows.is_empty() or typeof(rows[0]) != TYPE_STRING or rows[0].is_empty():
		return false
	var new_walls := {}
	var new_goals := {}
	var new_boxes := {}
	var new_player := Vector2i.ZERO
	var players := 0
	var row_width: int = rows[0].length()
	for row in range(rows.size()):
		if typeof(rows[row]) != TYPE_STRING or rows[row].length() != row_width:
			return false
		for col in range(row_width):
			var cell: String = rows[row].substr(col, 1)
			if cell not in ["#", " ", ".", "@", "+", "$", "*"]:
				return false
			var position := Vector2i(col, row)
			if cell == "#":
				new_walls[position] = true
			if cell in [".", "+", "*"]:
				new_goals[position] = true
			if cell in ["$", "*"]:
				new_boxes[position] = true
			if cell in ["@", "+"]:
				players += 1
				new_player = position
	if players != 1 or new_boxes.is_empty() or new_boxes.size() != new_goals.size():
		return false
	width = row_width
	height = rows.size()
	walls = new_walls
	goals = new_goals
	boxes = new_boxes
	player = new_player
	moves = 0
	pushes = 0
	_update_won()
	return true

func movement_error(direction: String) -> String:
	if not DIRECTIONS.has(direction):
		return "invalid_direction"
	if won:
		return "level_already_completed"
	var next: Vector2i = player + DIRECTIONS[direction]
	if _blocked(next):
		return "wall_collision"
	if boxes.has(next):
		var beyond: Vector2i = next + DIRECTIONS[direction]
		if _blocked(beyond) or boxes.has(beyond):
			return "box_blocked"
	return ""

func move(direction: String) -> Dictionary:
	var error := movement_error(direction)
	if error != "":
		return {"ok": false, "error": error}
	var next: Vector2i = player + DIRECTIONS[direction]
	var pushed := boxes.has(next)
	if pushed:
		boxes.erase(next)
		boxes[next + DIRECTIONS[direction]] = true
		pushes += 1
	player = next
	moves += 1
	_update_won()
	return {"ok": true, "pushed": pushed, "row": player.y, "col": player.x, "won": won}

func snapshot() -> Dictionary:
	var board: Array[String] = []
	for row in range(height):
		var line := ""
		for col in range(width):
			var position := Vector2i(col, row)
			var cell := "." if goals.has(position) else " "
			if walls.has(position):
				cell = "#"
			elif boxes.has(position):
				cell = "*" if goals.has(position) else "$"
			elif player == position:
				cell = "+" if goals.has(position) else "@"
			line += cell
		board.append(line)
	return {"format": "sokoban/ascii-v1", "board": board, "moves": moves, "pushes": pushes, "won": won}

func _blocked(position: Vector2i) -> bool:
	return position.x < 0 or position.y < 0 or position.x >= width or position.y >= height or walls.has(position)

func _update_won() -> void:
	won = not boxes.is_empty()
	for position in boxes:
		if not goals.has(position):
			won = false
			return
