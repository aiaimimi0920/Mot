extends RefCounted
## The player sees +1 on the card. Only the game knows how fast the
## machine heats up. At 7 or above the cooler button is no longer usable.
static func card(profile: String) -> PackedStringArray:
	if profile.begins_with("adapt-"):
		return feedback(profile)
	var steps := 4 if profile == "risk-now" else 5
	var cap := 7 if steps == 4 else (10 if profile == "risk-room" else 8)
	var goal := "多表目标：产=%d，温=0至20，电=0。" % steps
	var effects := "按键效果：快制（产+1，温+1，电-1）"
	var gate := "按键前提：快制（电=1至%d）" % steps
	var limit := "拍末限制：第1至%d拍温=0至%d。读数不得为负。" % [steps,cap]
	var actions := "快制:电>0:产+1,温+2,电-1"
	if profile != "risk-none":
		effects += "；稳制（产+1，温+0，电-1）"
		gate += "；稳制（温=0至6，电=1至%d）" % steps
		actions += ";稳制:温<7,电>0:产+1,电-1"
	if profile == "risk-reset":
		actions += ";*:步>3:温-1"
	elif profile == "risk-once":
		actions += ";*:步<3:温-1;*:步>3:温-1"
	return PackedStringArray(["00-16","温控观察",goal+effects+"。"+gate+"。"+limit,str(steps),
		"产=0,温=0,电=%d" % steps,"产=%d,温<21,电=0" % steps,"温>%d" % cap,actions])

## Both generators expose exactly the same card for clear and stay.
## Only the fourth settlement reveals which world the player is in.
static func feedback(profile: String) -> PackedStringArray:
	var cap := 10 if profile == "adapt-known" else 8
	var precise := 1 if profile == "adapt-gain" else 2
	var steady := 2 if profile == "adapt-equal" else 1
	var budget := 7 if profile in ["adapt-known","adapt-gain"] else (5 if profile in ["adapt-tight","adapt-equal"] else 6)
	var goal := "多表目标：产=%d，温=%d。" % [cap+2,cap]
	var effects := "按键效果：快制（产+2，温+1）；精制（产+%d，温+2）；稳制（产+%d，温+0）。" % [precise,steady]
	var gate := "按键前提：精制（温=0至%d）。拍末限制：第1至%d拍温=0至%d。读数不得为负。" % [cap-2,budget,cap]
	var actions := "快制:-:产+2,温+2;精制:温<%d:产+%d,温+2;稳制:-:产+%d" % [cap-1,precise,steady]
	if profile == "adapt-clear":
		actions += ";*:步>3:温-1"
	return PackedStringArray(["00-17","工位观察",goal+effects+gate,str(budget),"产=0,温=0",
		"产=%d,温=%d" % [cap+2,cap],"温>%d" % cap,actions])
