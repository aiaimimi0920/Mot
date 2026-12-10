extends SceneTree
## CLI & CI Automated Natural-Language Regression Entry for `开宝箱` (3-Chest Hidden-Treasure Game, 10 Cases: `CC01`..`CC10`).

var _shell: Control = null
var _started: bool = false
var _done: bool = false
var _exit_code: int = 0
var _shutdown_timer: float = 0.0

func _init() -> void:
	print("==================================================================")
	print(" Mot G2A · 开宝箱（1元/10元/100元）10 项隐藏信息与记忆自动回归测试")
	print("==================================================================")

func _process(delta: float) -> bool:
	if not _started:
		_started = true
		var main_packed := load("res://main.tscn") as PackedScene
		if main_packed == null:
			printerr("[FATAL] Cannot load res://main.tscn")
			quit(2)
			return true
		_shell = main_packed.instantiate() as Control
		root.add_child(_shell)
		_shell._on_game_selected(2)
		_shell._switch_sidebar_tab(true)

		var runner: MotChestNLTestRunner = _shell.get("chest_test_runner")
		runner.suite_finished.connect(_on_suite_finished)

		var target_indices := _parse_requested_cases()
		runner.run_indices(target_indices)
		return false

	if _done:
		_shutdown_timer += delta
		if _shutdown_timer >= 0.35:
			if _shell != null and _shell.get("listener") != null:
				_shell.listener.stop_listener()
			quit(_exit_code)
			return true

	return false

func _parse_requested_cases() -> Array[int]:
	var indices: Array[int] = []
	for arg in OS.get_cmdline_user_args():
		if arg.begins_with("--cases=") or arg.begins_with("--case="):
			var raw := arg.substr(arg.find("=") + 1).strip_edges()
			for token in raw.split(",", false):
				var idx := MotChestNLTestSuite.find_index_by_id(token)
				if idx >= 0 and not indices.has(idx):
					indices.append(idx)
	if indices.is_empty():
		for i in range(MotChestNLTestSuite.count()):
			indices.append(i)
	return indices

func _on_suite_finished(passed_count: int, total: int, results: Array) -> void:
	print("")
	print("================== 开宝箱隐藏信息与正确选箱回归测试报告 ==================")
	for r in results:
		var badge := "PASS" if bool(r.get("passed", false)) else "FAIL"
		print("[%s] %s | %s | %.2fs | 终轮指令:「%s」 | %s" % [
			badge,
			str(r.get("id", "")),
			str(r.get("title", "")),
			float(r.get("elapsed_sec", 0.0)),
			str(r.get("command", "")),
			str(r.get("detail", "")),
		])
	print("==========================================================================")
	print("RESULT: %d / %d PASSED" % [passed_count, total])

	if _shell != null and _shell.get("sdk") != null:
		_shell.sdk.report_player_presence(false, 0)
	_exit_code = 0 if passed_count == total else 1
	_done = true
