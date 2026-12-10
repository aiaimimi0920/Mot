class_name MotSokobanNLTestRunner
extends Node
## Automated end-to-end runner for `MotSokobanNLTestSuite`.
## Drives real natural-language player commands through `MotTestbedShell` -> `G2AOriginSDK` ->
## `mot-platform / mot-hub-cli` -> `mot-providerd` -> `LLM` and verifies final world state.

signal suite_started(total: int)
signal case_started(case_idx: int, case_def: Dictionary)
signal case_finished(case_idx: int, result: Dictionary)
signal suite_finished(passed_count: int, total: int, results: Array)

enum Phase {
	IDLE,
	PREPARE_SCENE,
	WAIT_SYNC_SETTLE,
	RUNNING_CASE,
	COOLDOWN_NEXT,
}

var shell: Control = null
var is_running: bool = false

var _phase: Phase = Phase.IDLE
var _queue_indices: Array[int] = []
var _cursor: int = 0
var _results: Array = []

var _active_case_idx: int = -1
var _active_case: Dictionary = {}
var _phase_elapsed: float = 0.0
var _case_elapsed: float = 0.0
var _last_activity_at: float = 0.0
var _last_seen_moves: int = 0
var _last_seen_feedback: String = ""
var _chat_received_in_case: bool = false
var _chat_received_at: float = 0.0
var _bound_chat_sdk: G2AOriginSDK = null

func run_all() -> void:
	var all_idx: Array[int] = []
	for i in range(MotSokobanNLTestSuite.count()):
		all_idx.append(i)
	run_indices(all_idx)

func run_single(case_idx: int) -> void:
	if case_idx < 0 or case_idx >= MotSokobanNLTestSuite.count():
		return
	run_indices([case_idx])

func run_indices(indices: Array[int]) -> void:
	if shell == null or indices.is_empty():
		return
	stop_run(false)
	_queue_indices = indices.duplicate()
	_cursor = 0
	_results.clear()
	is_running = true
	suite_started.emit(_queue_indices.size())
	_phase = Phase.PREPARE_SCENE
	_phase_elapsed = 0.0

func stop_run(abort_active_queue: bool = true) -> void:
	_unbind_chat_listener()
	if is_running and abort_active_queue and shell != null and shell.get("sdk") != null:
		shell.sdk.report_emergency_stop()
	is_running = false
	_phase = Phase.IDLE
	_queue_indices.clear()

func _process(delta: float) -> void:
	if not is_running or shell == null:
		return

	_phase_elapsed += delta

	match _phase:
		Phase.PREPARE_SCENE:
			_start_current_case_scene()

		Phase.WAIT_SYNC_SETTLE:
			var sdk: G2AOriginSDK = shell.get("sdk")
			var connected: bool = bool(shell.get("hub_connected"))
			var queue_clear: bool = (sdk != null and not sdk._http_busy and sdk._outbound_queue.is_empty())
			var min_settle: float = 1.10 if _cursor == 0 else 0.45
			if (connected and queue_clear and _phase_elapsed >= min_settle) or _phase_elapsed >= 3.0:
				_dispatch_case_command()

		Phase.RUNNING_CASE:
			_poll_running_case(delta)

		Phase.COOLDOWN_NEXT:
			if _phase_elapsed >= 0.45:
				_cursor += 1
				if _cursor >= _queue_indices.size():
					_finish_suite()
				else:
					_phase = Phase.PREPARE_SCENE
					_phase_elapsed = 0.0

func _start_current_case_scene() -> void:
	_active_case_idx = _queue_indices[_cursor]
	_active_case = MotSokobanNLTestSuite.get_case(_active_case_idx)
	var target_pair := MotSceneRegistry.find_by_query(str(_active_case["scene_id"]))
	if target_pair.x < 0:
		_record_case_outcome(false, "scene_not_found:" + str(_active_case["scene_id"]))
		return

	# Always mount fresh or hard-reset so every test starts from clean initial board & new Epoch
	if int(shell.get("current_game_idx")) == target_pair.x and int(shell.get("current_scene_idx")) == target_pair.y and shell.get("active_scene") != null:
		shell._on_reset_scene_pressed()
	else:
		shell._select_and_mount(target_pair.x, target_pair.y, false)

	case_started.emit(_active_case_idx, _active_case)
	_phase = Phase.WAIT_SYNC_SETTLE
	_phase_elapsed = 0.0

func _dispatch_case_command() -> void:
	var scene = shell.get("active_scene")
	var sdk: G2AOriginSDK = shell.get("sdk")
	if scene == null or sdk == null:
		_record_case_outcome(false, "sdk_or_scene_unavailable")
		return

	_bind_chat_listener(sdk)
	_case_elapsed = 0.0
	_last_activity_at = 0.0
	_last_seen_moves = int(scene.get("moves"))
	_last_seen_feedback = str(scene.get("last_feedback"))
	_chat_received_in_case = false
	_chat_received_at = 0.0

	var prompt := str(_active_case["command"])
	shell._send_player_command(prompt)
	_phase = Phase.RUNNING_CASE
	_phase_elapsed = 0.0

func _poll_running_case(delta: float) -> void:
	_case_elapsed += delta
	var scene = shell.get("active_scene")
	if scene == null:
		_record_case_outcome(false, "active_scene_lost")
		return

	var cur_moves := int(scene.get("moves"))
	var cur_fb := str(scene.get("last_feedback"))
	var busy := bool(scene.get("step_busy"))

	if busy or cur_moves != _last_seen_moves or cur_fb != _last_seen_feedback:
		_last_seen_moves = cur_moves
		_last_seen_feedback = cur_fb
		_last_activity_at = _case_elapsed

	if busy:
		return

	var snap: Dictionary = scene.snapshot_world()
	var eval_res := MotSokobanNLTestSuite.evaluate(str(_active_case["id"]), snap)
	var passed := bool(eval_res["passed"])
	var is_terminal := bool(_active_case.get("terminal_win", false))
	var quiet_sec := _case_elapsed - _last_activity_at
	var timeout_sec := float(_active_case.get("timeout_sec", 35.0))

	# 1. Terminal win cases (`won == true`): level cannot mutate further once won!
	if is_terminal and passed:
		_record_case_outcome(true, str(eval_res["detail"]))
		return

	# 2. Non-terminal constrained cases: verify companion actually settles and stops cleanly!
	if not is_terminal and passed:
		var chat_quiet := _chat_received_in_case and (_case_elapsed - _chat_received_at >= 1.1) and quiet_sec >= 1.1
		var action_quiet := (_last_activity_at > 0.0 and quiet_sec >= 2.3)
		if chat_quiet or action_quiet:
			_record_case_outcome(true, str(eval_res["detail"]))
			return

	# 3. Companion delivered chat and went completely silent across multi-gear window without reaching goal
	var last_event_at := maxf(_chat_received_at, _last_activity_at)
	if not passed and _chat_received_in_case and (_case_elapsed - last_event_at >= 13.0) and _case_elapsed >= 14.0:
		_record_case_outcome(false, "伴玩已静默但未满足断言: " + str(eval_res["detail"]))
		return

	# 4. Hard timeout
	if _case_elapsed >= timeout_sec:
		_record_case_outcome(passed, ("超时未完成: " if not passed else "") + str(eval_res["detail"]))

func _record_case_outcome(passed: bool, detail: String) -> void:
	_unbind_chat_listener()
	# Ensure no leftover in-flight provider queue continues into next case
	var sdk: G2AOriginSDK = shell.get("sdk") if shell != null else null
	if sdk != null and not passed:
		sdk.report_emergency_stop()

	var rec := {
		"index": _active_case_idx,
		"id": str(_active_case.get("id", "")),
		"title": str(_active_case.get("title", "")),
		"scene_id": str(_active_case.get("scene_id", "")),
		"command": str(_active_case.get("command", "")),
		"passed": passed,
		"elapsed_sec": snappedf(_case_elapsed, 0.01),
		"detail": detail,
	}
	_results.append(rec)
	case_finished.emit(_active_case_idx, rec)
	_phase = Phase.COOLDOWN_NEXT
	_phase_elapsed = 0.0

func _finish_suite() -> void:
	is_running = false
	_phase = Phase.IDLE
	var pass_cnt := 0
	for r in _results:
		if bool(r.get("passed", false)):
			pass_cnt += 1
	suite_finished.emit(pass_cnt, _results.size(), _results.duplicate(true))

func _bind_chat_listener(sdk: G2AOriginSDK) -> void:
	_unbind_chat_listener()
	_bound_chat_sdk = sdk
	if _bound_chat_sdk != null and not _bound_chat_sdk.ai_chat_delivered.is_connected(_on_case_chat):
		_bound_chat_sdk.ai_chat_delivered.connect(_on_case_chat)

func _unbind_chat_listener() -> void:
	if _bound_chat_sdk != null and is_instance_valid(_bound_chat_sdk):
		if _bound_chat_sdk.ai_chat_delivered.is_connected(_on_case_chat):
			_bound_chat_sdk.ai_chat_delivered.disconnect(_on_case_chat)
	_bound_chat_sdk = null

func _on_case_chat(_audience: String, _text: String) -> void:
	_chat_received_in_case = true
	_chat_received_at = _case_elapsed
