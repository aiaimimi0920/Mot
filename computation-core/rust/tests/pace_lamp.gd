extends "pace_player.gd"
## One unmodified catalog card. Only the game loads it; the follower sees
## the same panel and buttons as on every other run. No win oracle here.
func multi_card(_profile: String) -> PackedStringArray:
	return preload("res://world.gd").catalog()["08-10"]
