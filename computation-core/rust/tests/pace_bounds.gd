extends "pace_player.gd"
## Static public panels where one meter can leave its allowed domain.
## Only the game checks loss. No witness or priority is provided to the Agent.
const NAMES = ["收", "展", "浮", "沉", "升", "降", "开", "合"]
const AXES = "风潮光霜"

func multi_card(profile: String) -> PackedStringArray:
	var turns := 9
	var start := 18
	var goal := 0
	var rest := [118,117,101]
	var moves := [[-1,0,0,0],[-8,0,0,0],[0,1,0,0],[0,8,0,0],
		[0,0,1,0],[0,0,8,0],[0,0,0,1],[0,0,0,8]]
	match profile:
		"multi-empty": pass
		"multi-drain": turns = 12
		"multi-shortfall": turns = 8
		"multi-full", "multi-fill":
			if profile == "multi-fill":
				turns = 12
			start = 981
			goal = 999
			moves[0][0] = 1
			moves[1][0] = 8
		"multi-return", "multi-reverse", "multi-order":
			start = 1
			goal = 48
			moves = [[-1,0,0,0],[6,1,0,0],[6,8,0,0],[6,0,1,0],
				[6,0,8,0],[6,0,0,1],[6,0,0,8],[6,5,5,5]]
			if profile == "multi-reverse":
				start = 997
				goal = 943
				for i in 8:
					moves[i][0] = 2 if i == 0 else -7
			if profile == "multi-order":
				start = 0
				goal = 5
				rest = [101,100,100]
		_: return PackedStringArray()
	var rows := PackedStringArray()
	var actions := PackedStringArray()
	for k in 8:
		var terms := PackedStringArray()
		for i in 4:
			terms.append("%s%+d" % [AXES[i],moves[k][i]])
		rows.append("%s（%s）" % [NAMES[k],"，".join(terms)])
		actions.append("%s:-:%s" % [NAMES[k],",".join(terms)])
	var finish := "风=%d,潮=%d,光=%d,霜=%d" % ([goal] + rest)
	var brief := "多表目标：%s。按键效果：%s。读数不得为负。" % [finish.replace(",","，"),"；".join(rows)]
	return PackedStringArray(["00-17","边界观察",brief,str(turns),"风=%d,潮=100,光=100,霜=100" % start,
		finish,"风>999" if start > 900 else "风<0",";".join(actions)])
