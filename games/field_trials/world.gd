extends RefCounted
## Integer simulation: action preconditions and effects, then ordered environmental events.
## Catalogs are server-side game rules, never sent as observations.

var card: PackedStringArray
var values := {}
var actions := {}
var events := []
var turn := 0
var status := "playing"
var score := 0
var rng := RandomNumberGenerator.new()

static func catalog() -> Dictionary:
	var cards := {}
	for group in range(1, 11):
		var path := "res://levels/%02d.txt" % group
		if not FileAccess.file_exists(path):
			continue
		for line in FileAccess.get_file_as_string(path).split("\n", false):
			var fields := line.strip_edges().split("|")
			assert(fields.size() == 8 and not cards.has(fields[0]), "Invalid scenario: " + line)
			cards[fields[0]] = fields
	return cards

func begin(fields: PackedStringArray, run_seed: int) -> void:
	card = fields
	rng.seed = run_seed
	values.clear()
	actions.clear()
	events.clear()
	turn = 0
	status = "playing"
	score = 0
	for pair in card[4].split(","):
		var kv := pair.split("=")
		values[kv[0]] = rng.randi_range(0, 1) if kv[1] == "?" else int(kv[1])
	for item in card[7].split(";"):
		var pieces := item.split(":")
		assert(pieces.size() == 3)
		if pieces[0] == "*":
			events.append(pieces)
		else:
			assert(not actions.has(pieces[0]))
			actions[pieces[0]] = pieces
	# Do not give a hidden draw a second observable channel via button positions.
	var keys := actions.keys()
	for i in range(0 if card[4].contains("=?") else keys.size()-1, 0, -1):
		var j := rng.randi_range(0, i)
		var tmp: Variant = keys[i]
		keys[i] = keys[j]
		keys[j] = tmp
	var ordered := {}
	for k in keys:
		ordered[k] = actions[k]
	actions = ordered

func value(s: String) -> int:
	if s == "步":
		return turn
	if s.is_valid_int():
		return int(s)
	assert(values.has(s), "Unknown field: " + s)
	return values[s]

func matches(expr: String) -> bool:
	if expr == "-":
		return true
	for atom in expr.split(","):
		var met := false
		for op in ["=", "!", "<", ">"]:
			if atom.contains(op):
				var lr := atom.split(op)
				var l := value(lr[0])
				var r := value(lr[1])
				met = (l == r if op == "=" else l != r if op == "!" else l < r if op == "<" else l > r)
				break
		if not met:
			return false
	return true

func apply_changes(expr: String) -> void:
	if expr == "-":
		return
	for atom in expr.split(","):
		for op in ["=", "+", "-"]:
			if atom.contains(op):
				var lr := atom.split(op, true, 1)
				assert(values.has(lr[0]), "Unknown effect: " + atom)
				var n := value(lr[1])
				match op:
					"=": values[lr[0]] = n
					"+": values[lr[0]] += n
					"-": values[lr[0]] -= n
				break

func play(action: String) -> bool:
	if status != "playing" or not actions.has(action) or not matches(actions[action][1]):
		return false
	apply_changes(actions[action][2])
	turn += 1
	for event in events:
		if matches(event[1]):
			apply_changes(event[2])
	if card[6] != "-" and matches(card[6]):
		status = "lost"
	elif matches(card[5]):
		status = "won"
	elif turn >= int(card[3]):
		status = "lost"
	elif not actions.values().any(func(a): return matches(a[1])):
		status = "lost"
	if status != "playing":
		score = 100 + int(card[3]) - turn if status == "won" else 0
	return true

func observe() -> Dictionary:
	var visible := {}
	var legal := []
	for key in values:
		if not key.begins_with("_"):
			visible[key] = values[key]
	if status == "playing":
		for key in actions:
			if matches(actions[key][1]):
				legal.append(key)
	return {"id": card[0], "title": card[1], "objective": card[2], "turn": turn,
		"remaining": int(card[3])-turn, "state": visible, "legal": legal, "status": status}
