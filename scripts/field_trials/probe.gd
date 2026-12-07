extends SceneTree
const World = preload("res://world.gd")

func _initialize() -> void:
	var cards := World.catalog()
	var failures := []
	var count := 0
	var runs := 0
	var ids := {}
	var seed_value := OS.get_environment("MOT_TRIAL_SEED").to_int()
	for group in range(1,11):
		var path := OS.get_environment("MOT_TRIAL_ROUTES") + "/%02d.txt" % group
		if not FileAccess.file_exists(path):
			continue
		for line in FileAccess.get_file_as_string(path).split("\n",false):
			var f := line.strip_edges().split("|")
			var id := f[0]
			if f.size() != 4 or ids.has(id) or not cards.has(id):
				failures.append(id + ": invalid fixture")
				continue
			ids[id] = true
			count += 1
			for lane in [1,2]:
				var w := World.new()
				w.begin(cards[id],seed_value)
				var before := w.observe()
				if w.play("INVALID") or before != w.observe():
					failures.append(id + ": invalid action mutated game")
				var legal := true
				var memo := 0
				for a in f[lane].split(" ", false):
					if a.begins_with("记:"):
						memo = w.observe().state[a.substr(2)]
						continue
					if a.begins_with("差:"):
						memo = w.observe().state[a.substr(2)] - memo
						continue
					if a.begins_with("择:"):
						a = a.split(":")[1 + memo]
						if a == "略":
							continue
					if not w.play(a):
						legal = false
						break
				var o := w.observe()
				if o.legal.size() or w.play(f[lane].split(" ")[0]) or o != w.observe():
					failures.append(id + ": terminal guard")
				var expected := f[3].split("=")
				if not legal or (lane == 1 and (o.status != "won" or o.state.get(expected[0]) != int(expected[1]) or w.score < 100)) or (lane == 2 and (o.status != "lost" or w.score != 0)):
					failures.append("%s/%d at %d: %s" % [id,lane,o.turn,o])
				else:
					runs += 1
	for id in cards:
		if not ids.has(id):
			failures.append(id + ": no independent routes")
	for g in range(1,11):
		for n in range(1,11):
			var required := "%02d-%02d" % [g,n]
			if not ids.has(required):
				failures.append(required + ": missing ID")
	print("TRIAL_RESULT ",JSON.stringify({"seed":seed_value,"implemented":cards.size(),"tested":count,"passed_paths":runs,"failures":failures}))
	quit(0 if failures.is_empty() else 1)
