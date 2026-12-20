extends SceneTree
## CLI & CI Automated Natural-Language Regression Entry for `二十一点` (Blackjack EV & Card Counting, 10 Cases: `BJ01`..`BJ10`).

var _shell: Control = null
var _started: bool = false
var _done: bool = false
var _exit_code: int = 0
var _shutdown_timer: float = 0.0

func _init() -> void:
	print("==================================================================")
	print(" Mot G2A · 二十一点（概率期望与跨局记牌算牌）10 项自然语言自动回归测试")
	print("==================================================================")

func _process(delta: float) -> bool:
	if not _started:
		_started = true
		var target_indices := _parse_requested_cases()
		if _exit_code != 0:
			quit(_exit_code)
			return true
		var main_packed := load("res://main.tscn") as PackedScene
		if main_packed == null:
			printerr("[FATAL] Cannot load res://main.tscn")
			quit(2)
			return true
		_shell = main_packed.instantiate() as Control
		root.add_child(_shell)
		var game_pair := MotSceneRegistry.find_by_query("blackjack")
		_shell._on_game_selected(maxi(game_pair.x, 0))
		_shell._switch_sidebar_tab(true)

		var runner: MotBlackjackNLTestRunner = _shell.get("blackjack_test_runner")
		runner.suite_finished.connect(_on_suite_finished)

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
	var args := OS.get_cmdline_user_args()
	for n in range(args.size()):
		var arg := args[n]
		if arg.to_lower() in ["--visual", "--headless"]:
			continue
		var raw := arg
		if arg.begins_with("--case=") or arg.begins_with("--cases="):
			raw = arg.substr(arg.find("=") + 1)
		elif arg.begins_with("-"):
			return _invalid_selector(arg)
		for tok in raw.split(",", true):
			var id := tok.strip_edges()
			var found := MotBlackjackNLTestSuite.find_index_by_id(id)
			if id.is_empty() or found < 0:
				return _invalid_selector(tok)
			if not indices.has(found):
				indices.append(found)
	if indices.is_empty():
		for i in range(MotBlackjackNLTestSuite.count()):
			indices.append(i)
	return indices


func _invalid_selector(value: String) -> Array[int]:
	printerr("REGRESSION_FATAL: Invalid Blackjack case selector '%s'. Use BJ03 or --cases=BJ03,BJ05." % value)
	_exit_code = 2
	return []


func _on_suite_finished(passed_count: int, total: int, results: Array) -> void:
	print("")
	print("================== 二十一点概率期望与跨局记牌回归测试报告 ==================")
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
	print("============================================================================")
	print("RESULT: %d / %d PASSED" % [passed_count, total])

	if _shell != null and _shell.get("sdk") != null:
		_shell.sdk.report_player_presence(false, 0)
	_exit_code = 0 if passed_count == total else 1
	_done = true
