extends SceneTree
## Post-run only: reproduce observed boards and ask what a player with hindsight
## could still achieve. This script never runs in the connected game.
const World = preload("res://world.gd")
const Pace = preload("pace_player.gd")
const General = preload("pace_general.gd")
const Bounds = preload("pace_bounds.gd")
const Risk = preload("risk_card.gd")
const Cost = preload("score_feedback.gd")
var minimum := {}

func make_card(pace: Node, profile: String) -> PackedStringArray:
	match profile.get_slice("-", 0):
		"risk", "adapt": return Risk.card(profile)
		"trigger": return pace.trigger_card(profile)
		"pair": return pace.pair_card(profile)
		"multi": return pace.multi_card(profile)
	return PackedStringArray()

# Independent, uncapped forward enumeration for the static additive family.
# Read the game's actual settlement rules, not the public brief or Agent.
func static_best(game: RefCounted) -> int:
	if game.status != "playing":
		return game.turn if game.status == "won" else 0
	var keys: Array = game.values.keys()
	if keys.size() != 4 or game.card[6] not in ["-", "风<0", "风>999"] or not game.events.is_empty():
		return -1
	var start := Vector4i()
	for i in 4:
		start[i] = game.values[keys[i]]
	var moves: Array[Vector4i] = []
	for rule in game.actions.values():
		if rule[1] != "-":
			return -1
		var delta := Vector4i()
		var terms: PackedStringArray = rule[2].split(",")
		if terms.size() != 4:
			return -1
		for i in 4:
			var change := terms[i].trim_prefix(keys[i])
			if not change.is_valid_int() or change.left(1) not in ["+", "-"]:
				return -1
			delta[i] = int(change)
		moves.append(delta)
	var seen := {start: true}
	var frontier := [start]
	for turn in range(game.turn + 1, int(game.card[3]) + 1):
		var layer := []
		for state: Vector4i in frontier:
			for move in moves:
				var after := state + move
				if seen.has(after):
					continue
				seen[after] = true
				for i in 4:
					if after[i] < 0 or after[i] > 999:
						if keys[i] != "风" or game.card[6] != ("风<0" if after[i] < 0 else "风>999"):
							return -1
					game.values[keys[i]] = after[i]
				if game.card[6] != "-" and game.matches(game.card[6]):
					continue
				if game.matches(game.card[5]):
					return turn
				layer.append(after)
		frontier = layer
	return 0

func replay(pace: Node, receipt: Dictionary) -> Array:
	var profile: String = receipt.profile
	var general := pace is Bounds or General.CARDS.has(profile)
	var card := make_card(pace, profile)
	if card.size() != 8 or int(card[3]) < 1 or int(card[3]) > (12 if general else 7):
		return []
	var game := World.new()
	game.begin(card, 42)
	var prefix := []
	for frame in receipt.frames:
		if frame.turn > 0:
			var button: String = receipt.buttons[prefix.size()].button
			if not game.play(button):
				return []
			prefix.append(button)
		var obs := game.observe()
		if frame.turn != obs.turn or frame.status != obs.status or frame.remaining != obs.remaining \
				or frame.legal != obs.legal or frame.objective != str(obs.objective).sha256_text() \
				or frame.state.size() != obs.state.size():
			return []
		for key in obs.state:
			if frame.state.get(key) != obs.state[key]:
				return []
	if not minimum.has(profile):
		var fresh := World.new()
		fresh.begin(card, 42)
		minimum[profile] = static_best(fresh) if general else Cost.best(card, [])
	var finish: int = minimum[profile] if prefix.is_empty() else (
		static_best(game) if general else Cost.best(card, prefix))
	if minimum[profile] < 0 or finish < 0:
		return []
	return [minimum[profile], finish]

func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	if args.size() < 2:
		quit(1)
		return
	var pace: Node
	match args[0]:
		"base": pace = Pace.new()
		"dev", "holdout": pace = General.new()
		"bounds": pace = Bounds.new()
		_:
			quit(1)
			return
	var root := ProjectSettings.globalize_path(get_script().resource_path).get_base_dir().path_join("../target").simplify_path()
	var results := {}
	var valid := RegEx.create_from_string("^[0-9a-f]{32}$")
	for run in args.slice(1):
		if not valid.search(run) or results.has(run):
			break
		var text := FileAccess.get_file_as_string(root.path_join("live-%s/receipt.json" % run))
		var receipt = JSON.parse_string(text)
		if not receipt is Dictionary or receipt.get("schema") != "mot.follow.v1" or receipt.get("seed") != 42:
			break
		var result := replay(pace, receipt)
		if result.size() != 2:
			push_error("Replay mismatch for " + run)
			break
		results[run] = result
	pace.free()
	if results.is_empty() or results.size() != args.size() - 1:
		quit(1)
		return
	print("FOLLOW_REPLAY ", JSON.stringify(results))
	quit(0)
