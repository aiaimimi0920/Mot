extends SceneTree
## CLI & CI Automated Natural-Language & Large Cold-Catalog Regression Entry
## for `迷雾魔药讨伐` (`AE01`..`AE10`).

var _shell: Control = null
var _started: bool = false
var _done: bool = false
var _exit_code: int = 0
var _shutdown_timer: float = 0.0

func _init() -> void:
	print("==========================================================================")
	print(" Mot G2A · 迷雾魔药讨伐（本地冷数据仓·预过滤·边走边查·云端0字节卸载）10 项实测")
	print("==========================================================================")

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
		var game_pair := MotSceneRegistry.find_by_query("arcane_expedition")
		_shell._on_game_selected(maxi(game_pair.x, 0))
		_shell._switch_sidebar_tab(true)

		var runner: MotExpeditionNLTestRunner = _shell.get("expedition_test_runner")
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
				var idx := MotExpeditionNLTestSuite.find_index_by_id(token)
				if idx >= 0 and not indices.has(idx):
					indices.append(idx)
	if indices.is_empty():
		for i: int in range(MotExpeditionNLTestSuite.count()):
			indices.append(i)
	return indices

func _on_suite_finished(passed_count: int, total: int, results: Array) -> void:
	print("")
	print("================== 迷雾魔药讨伐 · 冷数据架构与边走边查回归报告 ==================")
	for r: Variant in results:
		var d: Dictionary = r as Dictionary
		var badge := "PASS" if bool(d.get("passed", false)) else "FAIL"
		print("[%s] %s | %s | %.2fs | 指令:「%s」 | %s" % [
			badge,
			str(d.get("id", "")),
			str(d.get("title", "")),
			float(d.get("elapsed_sec", 0.0)),
			str(d.get("command", "")),
			str(d.get("detail", "")),
		])
	print("================================================================================")
	print("RESULT: %d / %d PASSED" % [passed_count, total])

	if _shell != null and _shell.get("sdk") != null:
		_shell.sdk.report_player_presence(false, 0)
	_exit_code = 0 if passed_count == total else 1
	_done = true
