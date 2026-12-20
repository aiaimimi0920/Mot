extends "pace_player.gd"
## Four public meters, no events or conditions. Entries are [budget, lower
## endpoints, band widths, per-button changes]. No solution is stored.
const RACK = [[1,0,0,0], [8,0,0,0], [0,1,0,0], [0,8,0,0],
	[0,0,1,0], [0,0,8,0], [0,0,0,1], [0,0,0,8]]
const EXACT = [0,0,0,0]
const CARDS = {
	"multi-rack": [9, [118,117,101,101], EXACT, RACK],
	"multi-limit": [8, [118,117,101,101], EXACT, RACK],
	"multi-flow": [9, [114,107,91,108], EXACT, [
		[6,-1,0,0], [1,0,0,0], [0,7,0,1], [0,2,0,0],
		[0,0,-8,0], [0,0,-1,0], [0,0,0,6], [0,0,0,1]]],
	# Separate, fixed evaluation rows. Do not select or edit by Agent outcome.
	"multi-lake": [10, [68,90,87,96], [0,0,0,0], [
		[-8,0,0,0], [0,-6,0,0], [0,0,-7,0], [0,0,0,-2],
		[-8,0,0,0], [0,-4,0,0], [0,0,-6,0], [0,0,0,-2]]],
	"multi-forest": [9, [103,76,95,102], [0,0,0,0], [
		[-3,-7,-4,-7], [0,-8,7,8], [6,3,-8,-1], [3,-4,-3,-3],
		[-2,5,-5,-2], [-6,-3,2,-4], [8,3,-3,1], [-3,-5,2,2]]],
	"multi-dawn": [10, [93,113,77,104], [1,0,2,1], [
		[-1,1,-2,2], [-2,3,-7,-2], [-8,5,8,3], [1,5,5,7],
		[7,-3,-5,-2], [-4,-1,-2,2], [-6,8,-3,1], [-8,1,-7,-3]]],
	"multi-dusk": [11, [106,61,97,62], [0,0,0,0], [
		[-6,-6,-7,-4], [-5,4,-6,-1], [3,-4,-4,-8], [-5,-3,6,-7],
		[-1,-5,4,4], [8,0,2,-8], [7,-6,4,-3], [4,-8,-1,-3]]],
	"multi-fog": [12, [126,102,90,113], [1,0,2,1], [
		[-8,-4,1,4], [6,2,1,5], [2,-8,2,-4], [8,4,-4,2],
		[6,4,-3,6], [2,-7,-4,0], [-6,-2,1,-8], [2,5,1,3]]],
	"multi-rain": [10, [108,87,100,102], [0,0,0,0], [
		[6,-6,-8,-2], [-2,0,-4,0], [-4,-6,2,-2], [-6,8,6,2],
		[8,-8,2,-6], [6,0,-4,8], [6,-8,-4,4], [4,4,2,-2]]],
}
const METERS = "风潮光霜"
const LABELS = "松石竹泉星月沙云"

func multi_card(profile: String) -> PackedStringArray:
	var row: Array = CARDS[profile]
	var goals := PackedStringArray()
	var finish := PackedStringArray()
	var start := PackedStringArray()
	for i in 4:
		var name := METERS[i]
		var lo: int = row[1][i]
		var hi: int = lo + row[2][i]
		start.append(name + "=100")
		goals.append("%s=%d" % [name, lo] + ("至%d" % hi if hi != lo else ""))
		finish.append("%s>%d,%s<%d" % [name, lo-1, name, hi+1])
	var rows := PackedStringArray()
	var actions := PackedStringArray()
	for k in 8:
		var terms := PackedStringArray()
		for i in 4:
			terms.append("%s%+d" % [METERS[i], row[3][k][i]])
		rows.append("%s（%s）" % [LABELS[k], "，".join(terms)])
		actions.append("%s:-:%s" % [LABELS[k], ",".join(terms)])
	var brief := "多表目标：%s。按键效果：%s。读数不得为负。" % ["，".join(goals), "；".join(rows)]
	return PackedStringArray(["00-16", "调度观察", brief, str(row[0]), ",".join(start),
		",".join(finish), "-", ";".join(actions)])
