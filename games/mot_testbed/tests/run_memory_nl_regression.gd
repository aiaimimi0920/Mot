extends SceneTree
## CLI / Headless Automated Regression Entrypoint for the 10 Memory Match Natural-Language Test Cases.
## Usage:
##   MiDot.exe --headless --path games/mot_testbed --script res://tests/run_memory_nl_regression.gd
##   MiDot.exe --headless --path games/mot_testbed --script res://tests/run_memory_nl_regression.gd -- --cases=MC03,MC04

var _shell: Control = null
var _booted: bool = false
var _closing: bool = false
var _close_wait: float = 0.0
var _exit_code: int = 0

func _init() -> void:
	print("==================================================================")
	print(" Mot G2A · 16张记忆翻牌 10 项跨轮记忆自然语言端到端自动回归测试")
	print("==================================================================")

func _process(delta: float) -> bool:
	if not _booted:
		_booted = true
		var selected := _parse_requested_indices()
		if _exit_code != 0:
			quit(_exit_code)
			return true
		var packed := load("res://main.tscn") as PackedScene
		if packed == null:
			printerr("REGRESSION_FATAL: Failed to load res://main.tscn")
			quit(2)
			return true
		_shell = packed.instantiate() as Control
		root.add_child(_shell)

		# Switch shell to Game 02 (`memory_match`)
		var mem_pair := MotSceneRegistry.find_by_query("memory_match")
		if mem_pair.x >= 0:
			_shell._select_and_mount(mem_pair.x, 0, false)

		var runner: MotMemoryNLTestRunner = _shell.get("memory_test_runner")
		runner.suite_finished.connect(_on_suite_finished)

		if selected.is_empty():
			runner.run_all()
		else:
			runner.run_indices(selected)
		return false

	if _closing:
		_close_wait += delta
		if _close_wait >= 0.35:
			if _shell != null and _shell.get("listener") != null:
				_shell.listener.stop_listener()
			quit(_exit_code)
			return true

	return false

func _parse_requested_indices() -> Array[int]:
	var indices: Array[int] = []
	var args := OS.get_cmdline_user_args()
	for n in range(args.size()):
		var arg := args[n]
		if n == 0 and arg == "--visual":
			continue
		var raw := arg
		if arg.begins_with("--case=") or arg.begins_with("--cases="):
			raw = arg.substr(arg.find("=") + 1)
		elif arg.begins_with("-"):
			return _invalid_selector(arg)
		for tok in raw.split(",", true):
			var id := tok.strip_edges()
			var found := MotMemoryNLTestSuite.find_index_by_id(id)
			if id.is_empty() or found < 0:
				return _invalid_selector(tok)
			if not indices.has(found):
				indices.append(found)
	return indices


func _invalid_selector(value: String) -> Array[int]:
	printerr("REGRESSION_FATAL: Invalid memory case selector '%s'. Use MC03 or --cases=MC03,MC05." % value)
	_exit_code = 2
	return []


func _on_suite_finished(passed_count: int, total: int, results: Array) -> void:
	print("\n================== 16张记忆翻牌自然语言回归测试报告 ==================")
	for rec in results:
		var mark := "PASS" if bool(rec.get("passed", false)) else "FAIL"
		print("[%s] %s | %s | %.2fs | 终轮指令:「%s」 | %s" % [
			mark,
			str(rec.get("id", "")),
			str(rec.get("title", "")),
			float(rec.get("elapsed_sec", 0.0)),
			str(rec.get("command", "")),
			str(rec.get("detail", "")),
		])
	print("======================================================================")
	print("RESULT: %d / %d PASSED" % [passed_count, total])

	_exit_code = 0 if (passed_count == total and total > 0) else 1
	if _shell != null and _shell.get("sdk") != null:
		_shell.sdk.report_player_presence(false, 0)
	_closing = true
	_close_wait = 0.0
