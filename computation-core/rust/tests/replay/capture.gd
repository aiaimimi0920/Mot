extends SceneTree
## Fixture preparation only. Use a staged Field Trials project, never a live game.
## The fixture player always picks the first visible option, independent of the Agent.
func _initialize() -> void:
	var engine = load("res://world.gd")
	var cards: Dictionary = engine.catalog()
	var rows := {}
	var supplement := "--alternate-prefixes" in OS.get_cmdline_user_args()
	for id in cards:
		if supplement:
			if id in ["01-06","02-09","04-04","05-05","05-08","07-05","08-10","10-05"]:
				rows[id] = []
				# Fixed input policies, not a search for a win or an Agent answer.
				for prefix in [[1], [1,1], [1,0,1], [0,1,2]]:
					var sample = trace(engine, cards[id], prefix)
					if sample.is_empty():
						quit(1)
						return
					rows[id].append({"prefix":prefix,"frames":sample})
			continue
		rows[id] = trace(engine, cards[id], [])
		if rows[id].is_empty():
			quit(1)
			return
	var output := FileAccess.open("res://alternate-frames.json" if supplement else "res://public-frames.json", FileAccess.WRITE)
	if output == null:
		quit(1)
		return
	# One deterministic, independently inspectable public trace per line.
	var ids := rows.keys()
	ids.sort()
	output.store_string("{\n")
	for i in ids.size():
		var id: String = ids[i]
		output.store_string(JSON.stringify(id) + ":" + JSON.stringify(rows[id]) + (",\n" if i+1 < ids.size() else "\n"))
	output.store_string("}\n")
	output.close()
	quit()

func trace(engine, card, prefix: Array) -> Array:
	var world = engine.new()
	world.begin(card, 42)
	var frames := []
	for i in range(24):
		var frame: Dictionary = world.observe()
		frames.append(frame)
		if frame.legal.is_empty() or i == 23:
			break
		var index: int = prefix[i] if i < prefix.size() and prefix[i] < frame.legal.size() else 0
		if not world.play(frame.legal[index]):
			return []
	return frames
