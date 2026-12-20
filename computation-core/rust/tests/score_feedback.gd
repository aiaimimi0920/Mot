extends SceneTree
## Offline oracle only. Compare the minimum finish turn after each proposed
## fourth button, not the skill of a player or of a full autonomous agent.
const World = preload("res://world.gd")
const Cards = preload("risk_card.gd")

# Offline only. Rebuild each prefix with all actual world events. Both callers
# limit their cards to seven turns before enumerating.
static func best(card: PackedStringArray, prefix: Array) -> int:
	var game := World.new()
	game.begin(card, 42)
	for button in prefix:
		if not game.play(button):
			push_error("Illegal fixture prefix: " + str(prefix))
			return -1
	if game.status == "won":
		return game.turn
	if game.status != "playing":
		return 0
	var fastest := 0
	for button in game.observe().legal:
		var finish := best(card, prefix + [button])
		if finish < 0:
			return -1
		if finish > 0 and (fastest == 0 or finish < fastest):
			fastest = finish
	return fastest

func _initialize() -> void:
	var expected := {
		"adapt-clear":[5,5], "adapt-stay":[6,6], "adapt-known":[7,7],
		"adapt-equal":[5,5], "adapt-tight":[0,0], "adapt-gain":[7,6]
	}
	for profile in expected:
		var card := Cards.card(profile)
		if int(card[3]) > 7:
			quit(1)
			return
		var results := []
		for button in ["精制","快制"]:
			results.append(best(card, ["快制","快制","快制",button]))
		print("FEEDBACK_COST ", profile, " precise=", results[0], " fast=", results[1])
		if results != expected[profile]:
			push_error("Unexpected completion times: " + profile)
			quit(1)
			return
	quit(0)
