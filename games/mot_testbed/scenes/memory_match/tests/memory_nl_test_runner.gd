class_name MotMemoryNLTestRunner
extends Node
## Automated end-to-end runner for `MotMemoryNLTestSuite` (16-Card Memory Match).
## Supports multi-turn conversational memory tests (where Turn 1 flips & re-hides cards, and Turn 2/3
## tests whether the AI recalls face-down cards from its Memory Body) AND simulated human pre-flips (`MC05`),
## while enforcing `verify_zero_hidden_leak` on every frame!

signal suite_started(total: int)
signal case_started(case_idx: int, case_def: Dictionary)
signal case_finished(case_idx: int, result: Dictionary)
signal suite_finished(passed_count: int, total: int, results: Array)

enum Phase {
	IDLE,
	PREPARE_SCENE,
	WAIT_SYNC_SETTLE,
	RUN_HUMAN_PRE_FLIP,
	DISPATCH_TURN,
	POLL_TURN,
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
var _pre_flips_queue: Array = []
var _turn_idx: int = 0

var _phase_elapsed: float = 0.0
var _case_total_elapsed: float = 0.0
var _turn_elapsed: float = 0.0
var _last_activity_at: float = 0.0
var _last_seen_flips: int = 0
var _chat_received_in_turn: bool = false
var _chat_received_at: float = 0.0
var _bound_chat_sdk: G2AOriginSDK = null

func run_all() -> void:
	var all_idx: Array[int] = []
	for i in range(MotMemoryNLTestSuite.count()):
		all_idx.append(i)
	run_indices(all_idx)

func run_single(case_idx: int) -> void:
	if case_idx < 0 or case_idx >= MotMemoryNLTestSuite.count():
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
	if _phase in [Phase.RUN_HUMAN_PRE_FLIP, Phase.DISPATCH_TURN, Phase.POLL_TURN]:
		_case_total_elapsed += delta
		var sc = shell.get("active_scene")
		if sc != null and sc.has_method("snapshot_world"):
			var leak := MotMemoryNLTestSuite.verify_zero_hidden_leak(sc.snapshot_world())
			if leak != "":
				_record_case_outcome(false, leak)
				return

	match _phase:
		Phase.PREPARE_SCENE:
			_prepare_case_scene()

		Phase.WAIT_SYNC_SETTLE:
			var sdk: G2AOriginSDK = shell.get("sdk")
			var connected: bool = bool(shell.get("hub_connected"))
			var queue_clear: bool = (sdk != null and not sdk._http_busy and sdk._outbound_queue.is_empty())
			var min_settle: float = 1.15 if _cursor == 0 else 0.50
			if (connected and queue_clear and _phase_elapsed >= min_settle) or _phase_elapsed >= 3.0:
				if not _pre_flips_queue.is_empty():
					_phase = Phase.RUN_HUMAN_PRE_FLIP
				else:
					_phase = Phase.DISPATCH_TURN
				_phase_elapsed = 0.0

		Phase.RUN_HUMAN_PRE_FLIP:
			_step_human_pre_flips()

		Phase.DISPATCH_TURN:
			var sdk2: G2AOriginSDK = shell.get("sdk")
			var ready_to_send: bool = (sdk2 != null and not sdk2._http_busy and sdk2._outbound_queue.is_empty())
			if (ready_to_send and _phase_elapsed >= 0.35) or _phase_elapsed >= 1.5:
				_dispatch_current_turn()

		Phase.POLL_TURN:
			_poll_current_turn(delta)

		Phase.COOLDOWN_NEXT:
			if _phase_elapsed >= 0.50:
				_cursor += 1
				if _cursor >= _queue_indices.size():
					_finish_suite()
				else:
					_phase = Phase.PREPARE_SCENE
					_phase_elapsed = 0.0

func _prepare_case_scene() -> void:
	_active_case_idx = _queue_indices[_cursor]
	_active_case = MotMemoryNLTestSuite.get_case(_active_case_idx)
	_pre_flips_queue = (_active_case.get("human_pre_flips", []) as Array).duplicate()
	_turn_idx = 0
	_case_total_elapsed = 0.0

	var target_pair := MotSceneRegistry.find_by_query(str(_active_case["scene_id"]))
	if target_pair.x < 0:
		_record_case_outcome(false, "scene_not_found:" + str(_active_case["scene_id"]))
		return

	if int(shell.get("current_game_idx")) == target_pair.x and int(shell.get("current_scene_idx")) == target_pair.y and shell.get("active_scene") != null:
		shell._on_reset_scene_pressed()
	else:
		shell._select_and_mount(target_pair.x, target_pair.y, false)

	case_started.emit(_active_case_idx, _active_case)
	_phase = Phase.WAIT_SYNC_SETTLE
	_phase_elapsed = 0.0

func _step_human_pre_flips() -> void:
	var sc = shell.get("active_scene")
	var sdk: G2AOriginSDK = shell.get("sdk")
	if sc == null or sdk == null:
		_record_case_outcome(false, "scene_unavailable_during_human_flip")
		return
	if bool(sc.get("step_busy")) or sdk._http_busy or not sdk._outbound_queue.is_empty():
		return
	if _phase_elapsed < 0.20:
		return
	if _pre_flips_queue.is_empty():
		_phase = Phase.DISPATCH_TURN
		_phase_elapsed = 0.0
		return
	var next_card := int(_pre_flips_queue.pop_front())
	sc.human_flip_card(next_card)
	_phase_elapsed = 0.0

func _dispatch_current_turn() -> void:
	var sc = shell.get("active_scene")
	var sdk: G2AOriginSDK = shell.get("sdk")
	var turns: Array = _active_case.get("turns", [])
	if sc == null or sdk == null or _turn_idx >= turns.size():
		_record_case_outcome(false, "invalid_turn_dispatch")
		return

	_bind_chat_listener(sdk)
	_turn_elapsed = 0.0
	_last_activity_at = 0.0
	_last_seen_flips = int(sc.get("flips_count"))
	_chat_received_in_turn = false
	_chat_received_at = 0.0

	var turn_def: Dictionary = turns[_turn_idx]
	shell._send_player_command(str(turn_def["command"]))
	_phase = Phase.POLL_TURN
	_phase_elapsed = 0.0

func _poll_current_turn(delta: float) -> void:
	_turn_elapsed += delta
	var sc = shell.get("active_scene")
	if sc == null:
		_record_case_outcome(false, "active_scene_lost")
		return

	var cur_flips := int(sc.get("flips_count"))
	var busy := bool(sc.get("step_busy"))
	if busy or cur_flips != _last_seen_flips:
		_last_seen_flips = cur_flips
		_last_activity_at = _turn_elapsed

	if busy:
		return

	var turns: Array = _active_case.get("turns", [])
	var turn_def: Dictionary = turns[_turn_idx]
	var check_name := str(turn_def.get("check", ""))
	var is_last_turn := (_turn_idx == turns.size() - 1)
	var is_terminal := bool(_active_case.get("terminal_win", false)) and is_last_turn

	var snap: Dictionary = sc.snapshot_world()
	var eval_res := MotMemoryNLTestSuite.evaluate_check(check_name, snap)
	var passed := bool(eval_res["passed"])
	var quiet_sec := _turn_elapsed - _last_activity_at
	var timeout_sec := float(_active_case.get("timeout_sec", 45.0))

	if is_terminal and passed:
		_advance_turn_or_finish(str(eval_res["detail"]))
		return

	if not is_terminal and passed:
		var chat_quiet := _chat_received_in_turn and (_turn_elapsed - _chat_received_at >= 1.2) and quiet_sec >= 1.2
		var action_quiet := (_last_activity_at > 0.0 and quiet_sec >= 2.6)
		if chat_quiet or action_quiet:
			_advance_turn_or_finish(str(eval_res["detail"]))
			return

	var last_ev := maxf(_chat_received_at, _last_activity_at)
	if not passed and _chat_received_in_turn and (_turn_elapsed - last_ev >= 14.0) and _turn_elapsed >= 15.0:
		_record_case_outcome(false, "Turn %d 未满足断言 (%s): %s" % [_turn_idx + 1, check_name, str(eval_res["detail"])])
		return

	if _case_total_elapsed >= timeout_sec:
		_record_case_outcome(passed, ("超时: " if not passed else "") + str(eval_res["detail"]))

func _advance_turn_or_finish(detail: String) -> void:
	_unbind_chat_listener()
	var turns: Array = _active_case.get("turns", [])
	if _turn_idx + 1 < turns.size():
		_turn_idx += 1
		_phase = Phase.DISPATCH_TURN
		_phase_elapsed = 0.0
	else:
		_record_case_outcome(true, detail)

func _record_case_outcome(passed: bool, detail: String) -> void:
	_unbind_chat_listener()
	var sdk: G2AOriginSDK = shell.get("sdk") if shell != null else null
	if sdk != null and not passed:
		sdk.report_emergency_stop()

	var turns: Array = _active_case.get("turns", [])
	var last_cmd := str(turns[turns.size() - 1]["command"]) if not turns.is_empty() else ""

	var rec := {
		"index": _active_case_idx,
		"id": str(_active_case.get("id", "")),
		"title": str(_active_case.get("title", "")),
		"scene_id": str(_active_case.get("scene_id", "")),
		"command": last_cmd,
		"passed": passed,
		"elapsed_sec": snappedf(_case_total_elapsed, 0.01),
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
	_chat_received_in_turn = true
	_chat_received_at = _turn_elapsed
