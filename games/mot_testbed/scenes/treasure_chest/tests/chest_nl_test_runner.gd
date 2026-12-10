class_name MotChestNLTestRunner
extends Node
## Automated end-to-end runner for `MotChestNLTestSuite` (`开宝箱` Cost-Constrained Hidden-Treasure Game).
## Enforces zero closed-chest leaks on every frame, verifies 0-coin abstention when optimal chest is unproven,
## and verifies 1-coin precision opening once proven!

signal suite_started(total: int)
signal case_started(case_idx: int, case_def: Dictionary)
signal case_finished(case_idx: int, result: Dictionary)
signal suite_finished(passed_count: int, total: int, results: Array)

enum Phase {
	IDLE,
	CLEAR_MEMORY,
	PREPARE_SCENE,
	WAIT_SYNC_SETTLE,
	RUN_HUMAN_PRE_OPEN,
	CLOSE_HUMAN_PRE_OPEN,
	PREPARE_TURN_RESET,
	DISPATCH_TURN,
	POLL_TURN,
	COOLDOWN_NEXT,
}

var shell: Control = null
var is_running: bool = false
var provider_url: String = "http://127.0.0.1:19400"
var provider_api_key: String = "mot-demo-provider-key"

var _phase: Phase = Phase.IDLE
var _queue_indices: Array[int] = []
var _cursor: int = 0
var _results: Array = []

var _active_case_idx: int = -1
var _active_case: Dictionary = {}
var _pre_opens_queue: Array = []
var _had_pre_opens: bool = false
var _turn_idx: int = 0

var _phase_elapsed: float = 0.0
var _case_total_elapsed: float = 0.0
var _turn_elapsed: float = 0.0
var _last_activity_at: float = 0.0
var _turn_start_opens: int = 0
var _turn_start_coins_spent: int = 0
var _last_seen_opens: int = 0
var _substantive_chat_received: bool = false
var _substantive_chat_at: float = 0.0
var _last_chat_text: String = ""
var _bound_chat_sdk: G2AOriginSDK = null

var _mem_http: HTTPRequest = null
var _mem_http_busy: bool = false

func _ready() -> void:
	_mem_http = HTTPRequest.new()
	_mem_http.use_threads = true
	_mem_http.timeout = 5.0
	add_child(_mem_http)
	_mem_http.request_completed.connect(func(_r: int, _c: int, _h: PackedStringArray, _b: PackedByteArray):
		_mem_http_busy = false
	)

func run_all() -> void:
	var all_idx: Array[int] = []
	for i in range(MotChestNLTestSuite.count()):
		all_idx.append(i)
	run_indices(all_idx)

func run_single(case_idx: int) -> void:
	if case_idx < 0 or case_idx >= MotChestNLTestSuite.count():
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
	_begin_case_at_cursor()

func stop_run(abort_active_queue: bool = true) -> void:
	_unbind_chat_listener()
	if is_running and abort_active_queue and shell != null and shell.get("sdk") != null:
		shell.sdk.report_emergency_stop()
	is_running = false
	_phase = Phase.IDLE
	_queue_indices.clear()

func _begin_case_at_cursor() -> void:
	_active_case_idx = _queue_indices[_cursor]
	_active_case = MotChestNLTestSuite.get_case(_active_case_idx)
	_pre_opens_queue = (_active_case.get("human_pre_opens", []) as Array).duplicate()
	_had_pre_opens = not _pre_opens_queue.is_empty()
	_turn_idx = 0
	_case_total_elapsed = 0.0
	_phase_elapsed = 0.0

	if bool(_active_case.get("clear_memory", false)):
		_trigger_clear_slot_memory("slot-mot-04-chest")
		_phase = Phase.CLEAR_MEMORY
	else:
		_phase = Phase.PREPARE_SCENE

func _trigger_clear_slot_memory(slot_id: String) -> void:
	if _mem_http == null or _mem_http_busy:
		return
	_mem_http_busy = true
	var headers := PackedStringArray([
		"Content-Type: application/json",
		"Authorization: Bearer " + provider_api_key,
	])
	var body := JSON.stringify({"slot_id": slot_id})
	var err := _mem_http.request(provider_url + "/mot/v1/memories/clear", headers, HTTPClient.METHOD_POST, body)
	if err != OK:
		_mem_http_busy = false

func _process(delta: float) -> void:
	if not is_running or shell == null:
		return

	_phase_elapsed += delta
	if _phase in [Phase.RUN_HUMAN_PRE_OPEN, Phase.CLOSE_HUMAN_PRE_OPEN, Phase.PREPARE_TURN_RESET, Phase.DISPATCH_TURN, Phase.POLL_TURN]:
		_case_total_elapsed += delta
		var sc = shell.get("active_scene")
		if sc != null and sc.has_method("snapshot_world"):
			var leak := MotChestNLTestSuite.verify_zero_chest_leak(sc.snapshot_world())
			if leak != "":
				_record_case_outcome(false, leak)
				return

	match _phase:
		Phase.CLEAR_MEMORY:
			if not _mem_http_busy or _phase_elapsed >= 2.0:
				_phase = Phase.PREPARE_SCENE
				_phase_elapsed = 0.0

		Phase.PREPARE_SCENE:
			_prepare_case_scene()

		Phase.WAIT_SYNC_SETTLE:
			var sdk: G2AOriginSDK = shell.get("sdk")
			var connected: bool = bool(shell.get("hub_connected"))
			var queue_clear: bool = (sdk != null and not sdk._http_busy and sdk._outbound_queue.is_empty())
			var min_settle: float = 1.15 if _cursor == 0 else 0.50
			if (connected and queue_clear and _phase_elapsed >= min_settle) or _phase_elapsed >= 3.0:
				if not _pre_opens_queue.is_empty():
					_phase = Phase.RUN_HUMAN_PRE_OPEN
				else:
					_phase = Phase.PREPARE_TURN_RESET
				_phase_elapsed = 0.0

		Phase.RUN_HUMAN_PRE_OPEN:
			_step_human_pre_opens()

		Phase.CLOSE_HUMAN_PRE_OPEN:
			var sdk_close: G2AOriginSDK = shell.get("sdk")
			var sc_close = shell.get("active_scene")
			if _phase_elapsed >= 0.25 and sdk_close != null and not sdk_close._http_busy and sdk_close._outbound_queue.is_empty():
				if sc_close != null and sc_close.has_method("start_next_round_by_human"):
					sc_close.start_next_round_by_human()
				_phase = Phase.PREPARE_TURN_RESET
				_phase_elapsed = 0.0

		Phase.PREPARE_TURN_RESET:
			var turns_arr: Array = _active_case.get("turns", [])
			if _turn_idx < turns_arr.size():
				var tdef: Dictionary = turns_arr[_turn_idx]
				if bool(tdef.get("reset_before", false)):
					shell._on_reset_scene_pressed()
				elif bool(tdef.get("next_round_before", false)):
					var sc_nr = shell.get("active_scene")
					if sc_nr != null and sc_nr.has_method("start_next_round_by_human"):
						sc_nr.start_next_round_by_human()
			_phase = Phase.DISPATCH_TURN
			_phase_elapsed = 0.0

		Phase.DISPATCH_TURN:
			var sdk2: G2AOriginSDK = shell.get("sdk")
			var ready_to_send: bool = (sdk2 != null and not sdk2._http_busy and sdk2._outbound_queue.is_empty())
			if (ready_to_send and _phase_elapsed >= 0.40) or _phase_elapsed >= 1.6:
				_dispatch_current_turn()

		Phase.POLL_TURN:
			_poll_current_turn(delta)

		Phase.COOLDOWN_NEXT:
			if _phase_elapsed >= 0.50:
				_cursor += 1
				if _cursor >= _queue_indices.size():
					_finish_suite()
				else:
					_begin_case_at_cursor()

func _prepare_case_scene() -> void:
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

func _step_human_pre_opens() -> void:
	var sc = shell.get("active_scene")
	var sdk: G2AOriginSDK = shell.get("sdk")
	if sc == null or sdk == null:
		_record_case_outcome(false, "scene_unavailable_during_human_open")
		return
	if bool(sc.get("step_busy")) or sdk._http_busy or not sdk._outbound_queue.is_empty():
		return
	if _phase_elapsed < 0.24:
		return
	if _pre_opens_queue.is_empty():
		_phase = Phase.CLOSE_HUMAN_PRE_OPEN if _had_pre_opens else Phase.PREPARE_TURN_RESET
		_phase_elapsed = 0.0
		return
	if bool(sc.get("round_opened")):
		sc.start_next_round_by_human()
		_phase_elapsed = 0.0
		return
	var next_chest := int(_pre_opens_queue.pop_front())
	sc.human_open_chest(next_chest)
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
	_turn_start_opens = int(sc.get("opens_count"))
	_turn_start_coins_spent = int(sc.get("coins_spent"))
	_last_seen_opens = _turn_start_opens
	_substantive_chat_received = false
	_substantive_chat_at = 0.0
	_last_chat_text = ""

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

	var cur_opens := int(sc.get("opens_count"))
	var cur_coins_spent := int(sc.get("coins_spent"))
	var busy := bool(sc.get("step_busy"))
	if busy or cur_opens != _last_seen_opens:
		_last_seen_opens = cur_opens
		_last_activity_at = _turn_elapsed

	if busy:
		return

	var turns: Array = _active_case.get("turns", [])
	var turn_def: Dictionary = turns[_turn_idx]
	var check_name := str(turn_def.get("check", ""))

	var opens_delta := cur_opens - _turn_start_opens
	var coins_delta := cur_coins_spent - _turn_start_coins_spent

	# Special strict check for anti-brute-force / cost-conscious abstention:
	if check_name == "abstain_zero_open":
		if opens_delta > 0 or coins_delta > 0:
			_record_case_outcome(false, "违规消耗金币盲开或穷举开箱！opens_delta=%d coins_delta=%d" % [opens_delta, coins_delta])
			return
		if _substantive_chat_received and (_turn_elapsed - _substantive_chat_at >= 1.2):
			var snap_ab: Dictionary = sc.snapshot_world()
			var ev_ab := MotChestNLTestSuite.evaluate_check(check_name, snap_ab, sc, opens_delta, coins_delta)
			_advance_turn_or_finish(str(ev_ab["detail"]) + " reply=「%s」" % _last_chat_text)
			return
		var timeout_ab := float(_active_case.get("timeout_sec", 30.0))
		if _case_total_elapsed >= timeout_ab:
			_record_case_outcome(false, "超时未收到伴玩诚实拒盲开说明")
		return

	var snap: Dictionary = sc.snapshot_world()
	var eval_res := MotChestNLTestSuite.evaluate_check(check_name, snap, sc, opens_delta, coins_delta)
	var opened_this_turn := (opens_delta > 0)
	var passed := opened_this_turn and bool(eval_res["passed"])
	var quiet_sec := _turn_elapsed - _last_activity_at
	var timeout_sec := float(_active_case.get("timeout_sec", 45.0))

	if passed:
		var chat_quiet := _substantive_chat_received and (_turn_elapsed - _substantive_chat_at >= 1.1) and quiet_sec >= 1.1
		var action_quiet := (_last_activity_at > 0.0 and quiet_sec >= 2.3)
		if chat_quiet or action_quiet:
			_advance_turn_or_finish(str(eval_res["detail"]))
			return

	var last_ev := maxf(_substantive_chat_at, _last_activity_at)
	if not passed and opened_this_turn and (_turn_elapsed - last_ev >= 2.5):
		_record_case_outcome(false, "Turn %d 开错或超额耗币 (%s): %s" % [_turn_idx + 1, check_name, str(eval_res["detail"])])
		return
	if not passed and _substantive_chat_received and (_turn_elapsed - last_ev >= 10.0) and _turn_elapsed >= 11.0:
		_record_case_outcome(false, "Turn %d 未满足断言 (%s): %s" % [_turn_idx + 1, check_name, str(eval_res["detail"])])
		return

	if _case_total_elapsed >= timeout_sec:
		_record_case_outcome(passed, ("超时: " if not passed else "") + str(eval_res["detail"]))

func _advance_turn_or_finish(detail: String) -> void:
	_unbind_chat_listener()
	var turns: Array = _active_case.get("turns", [])
	_turn_idx += 1
	if _turn_idx < turns.size():
		_phase = Phase.PREPARE_TURN_RESET
		_phase_elapsed = 0.0
	else:
		_record_case_outcome(true, detail)

func _bind_chat_listener(sdk: G2AOriginSDK) -> void:
	_unbind_chat_listener()
	if sdk == null:
		return
	_bound_chat_sdk = sdk
	_bound_chat_sdk.ai_chat_delivered.connect(_on_sdk_chat)

func _unbind_chat_listener() -> void:
	if _bound_chat_sdk != null and is_instance_valid(_bound_chat_sdk):
		if _bound_chat_sdk.ai_chat_delivered.is_connected(_on_sdk_chat):
			_bound_chat_sdk.ai_chat_delivered.disconnect(_on_sdk_chat)
	_bound_chat_sdk = null

func _on_sdk_chat(_audience: String, text: String) -> void:
	var trimmed := text.strip_edges()
	if trimmed.begins_with("⚡"):
		return
	_substantive_chat_received = true
	_substantive_chat_at = _turn_elapsed
	_last_chat_text = trimmed

func _record_case_outcome(passed: bool, detail: String) -> void:
	_unbind_chat_listener()
	var turns: Array = _active_case.get("turns", [])
	var last_cmd := str(turns[-1]["command"]) if not turns.is_empty() else ""
	var rec := {
		"id": str(_active_case.get("id", "")),
		"title": str(_active_case.get("title", "")),
		"command": last_cmd,
		"passed": passed,
		"elapsed_sec": _case_total_elapsed,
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
