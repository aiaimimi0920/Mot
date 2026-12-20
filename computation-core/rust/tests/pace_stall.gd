extends "pace_player.gd"
## Separate controls: leave the original 20 fixtures and their replay hashes intact.
func pair_card(profile: String) -> PackedStringArray:
	var card := super.pair_card("pair-tight")
	if profile == "pair-stuck":
		# Same initial board and answer to the first two presses. A third press
		# at the same readings is also absorbed, unlike in pair-tight.
		card[7] = card[7].replace("步<3,暖=2", "暖=2,湿=1")
	elif profile == "pair-edge":
		card[3] = "4"
	else:
		push_error("Unknown stall control")
		get_tree().quit(2)
	return card
