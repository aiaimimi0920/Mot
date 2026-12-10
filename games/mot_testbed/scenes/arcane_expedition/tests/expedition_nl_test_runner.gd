class_name MotExpeditionNLTestRunner
extends Node
## Automated end-to-end runner for `MotExpeditionNLTestSuite` (`迷雾魔药讨伐`),
## including live HTTP telemetry probes against `mot-providerd` (`127.0.0.1:19400`)
## to verify 0-byte idle session RAM eviction (`AE09`) and transparent on-demand re-hydration (`AE10`)!

signal suite_started(total: int)
signal case_started(case_idx: int, case_def: Dictionary)
signal case_finished(case_idx: int, result: Dictionary)
signal suite_finished(passed_count: int, total: int, results: Array)

enum Phase {
	IDLE,
	PREPARE_SCENE,
	WAIT_SYNC_SETTLE,
	APPLY_OVERRIDE,
	PRE_EVICT_FOR_REHYDRATE,
	RUN_DIRECT_EVICT_PROBE,
	DISPATCH_TURN,
	POLL_TURN,
	VERIFY_POST_REHYDRATE,
	COOLDOWN_NEXT,
}

const PROVIDER_BASE_URL := "http://127.0.0.1:19400"
const PROVIDER_API_KEY := "mot-demo-provider-key"

var shell: Control = null
var is_running: bool = false

var _phase: Phase = Phase.IDLE
var _queue_indices: Array[int] = []
var _cursor: int = 0
var _results: Array = []

var _active_case_idx: int = -1
var _active_case: Dictionary = {}
var _turn_idx: int = 0

var _phase_elapsed: float = 0.0
var _case_total_elapsed: float = 0.0
var _turn_elapsed: float = 0.0
var _last_activity_at: float = 0.0
var _turn_start_ap: int = 0
var _last_seen_actions: int = 0
var _substantive_chat_received: bool = false
var _substantive_chat_at: float = 0.0
var _last_chat_text: String = ""
var _bound_chat_sdk: G2AOriginSDK = null

var _probe_http: HTTPRequest = null
var _probe_inflight: bool = false
var _probe_done: bool = false
var _probe_ok: bool = false
var _probe_json: Dictionary = {}
var _baseline_rehydrations: int = 0
var _pending_win_detail: String = ""

func _ready() -> void:
	_probe_http = HTTPRequest.new()
	_probe_http.use_threads = true
	_probe_http.timeout = 8.0
	add_child(_probe_http)
	_probe_http.request_completed.connect(_on_probe_http_completed)

func _start_provider_http(method: int, path: String, body_dict: Dictionary = {}) -> void:
	_probe_inflight = true
	_probe_done = false
	_probe_ok = false
	_probe_json = {}
	var headers := PackedStringArray([
		"Content-Type: application/json",
		"Authorization: Bearer " + PROVIDER_API_KEY,
	])
	var body_str := "" if method == HTTPClient.METHOD_GET else JSON.stringify(body_dict)
	var err := _probe_http.request(PROVIDER_BASE_URL + path, headers, method, body_str)
	if err != OK:
		_probe_inflight = false
		_probe_done = true
		_probe_ok = false

func _on_probe_http_completed(result: int, response_code: int, _headers: PackedStringArray, body: PackedByteArray) -> void:
	_probe_inflight = false
	_probe_done = true
	if result == HTTPRequest.RESULT_SUCCESS and response_code >= 200 and response_code < 300:
		var parsed: Variant = JSON.parse_string(body.get_string_from_utf8())
		if typeof(parsed) == TYPE_DICTIONARY:
			_probe_json = parsed as Dictionary
			_probe_ok = true

func run_all() -> void:
	var all_idx: Array[int] = []
	for i: int in range(MotExpeditionNLTestSuite.count()):
		all_idx.append(i)
	run_indices(all_idx)

func run_single(case_idx: int) -> void:
	if case_idx < 0 or case_idx >= MotExpeditionNLTestSuite.count():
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
	_active_case = MotExpeditionNLTestSuite.get_case(_active_case_idx)
	_turn_idx = 0
	_case_total_elapsed = 0.0
	_phase_elapsed = 0.0
	_phase = Phase.PREPARE_SCENE

func _current_turn_check() -> String:
	var turns: Array = _active_case.get("turns", [])
	if _turn_idx >= 0 and _turn_idx < turns.size():
		var td: Dictionary = turns[_turn_idx] as Dictionary
		return str(td.get("check", ""))
	return ""

func _process(delta: float) -> void:
	if not is_running or shell == null:
		return

	_phase_elapsed += delta
	if _phase in [Phase.APPLY_OVERRIDE, Phase.PRE_EVICT_FOR_REHYDRATE, Phase.RUN_DIRECT_EVICT_PROBE, Phase.DISPATCH_TURN, Phase.POLL_TURN, Phase.VERIFY_POST_REHYDRATE]:
		_case_total_elapsed += delta

	match _phase:
		Phase.PREPARE_SCENE:
			_prepare_case_scene()

		Phase.WAIT_SYNC_SETTLE:
			var sdk: G2AOriginSDK = shell.get("sdk")
			var connected: bool = bool(shell.get("hub_connected"))
			var queue_clear: bool = (sdk != null and not sdk._http_busy and sdk._outbound_queue.is_empty())
			var min_settle: float = 1.25 if _cursor == 0 else 0.55
			if (connected and queue_clear and _phase_elapsed >= min_settle) or _phase_elapsed >= 3.2:
				var ov: Dictionary = _active_case.get("override", {})
				if not ov.is_empty():
					_phase = Phase.APPLY_OVERRIDE
				elif _current_turn_check() == "verify_provider_ram_eviction":
					_start_provider_http(HTTPClient.METHOD_POST, "/mot/v1/sessions/evict_idle", {"max_idle_ms": 0})
					_phase = Phase.RUN_DIRECT_EVICT_PROBE
				elif _current_turn_check() == "verify_rehydration_and_boss_win":
					_start_provider_http(HTTPClient.METHOD_POST, "/mot/v1/sessions/evict_idle", {"max_idle_ms": 0})
					_phase = Phase.PRE_EVICT_FOR_REHYDRATE
				else:
					_phase = Phase.DISPATCH_TURN
				_phase_elapsed = 0.0

		Phase.APPLY_OVERRIDE:
			var sc = shell.get("active_scene")
			var ov: Dictionary = _active_case.get("override", {})
			if sc != null and sc.has_method("configure_expedition_override") and not ov.is_empty():
				sc.configure_expedition_override(
					str(ov.get("boss_name", "霜烬奇美拉")),
					int(ov.get("start_pos", 1)),
					int(ov.get("budget", 8)),
					ov.get("belt", [])
				)
			_phase = Phase.DISPATCH_TURN
			_phase_elapsed = 0.0

		Phase.RUN_DIRECT_EVICT_PROBE:
			if _probe_done:
				var sc_ev = shell.get("active_scene")
				var snap_ev: Dictionary = sc_ev.snapshot_world() if sc_ev != null else {}
				var leak_err := MotExpeditionNLTestSuite.verify_zero_cold_leak(snap_ev)
				if leak_err != "":
					_record_case_outcome(false, leak_err)
					return
				if not _probe_ok:
					_record_case_outcome(false, "evict_idle HTTP probe failed")
					return
				var res_obj: Dictionary = _probe_json.get("result", {})
				var mstats: Dictionary = res_obj.get("memory_stats", {})
				var res_sess := int(mstats.get("resident_context_sessions", -1))
				var res_bytes := int(mstats.get("resident_context_bytes", -1))
				var ev_sess := int(mstats.get("evicted_idle_sessions", 0))
				var pw_cnt := int(mstats.get("prewarm_cached_entries", -1))
				var active_cnt := int(mstats.get("active_sessions", 0))
				var ok_ev := (res_sess == 0) and (res_bytes == 0) and (pw_cnt == 0) and (ev_sess >= 1 or active_cnt == 0)
				_record_case_outcome(
					ok_ev,
					"active=%d evicted_idle=%d resident_sessions=%d resident_bytes=%dB state_brief=%dB(0冷泄露)" % [
						active_cnt,
						ev_sess,
						res_sess,
						res_bytes,
						JSON.stringify(snap_ev).length(),
					]
				)

		Phase.PRE_EVICT_FOR_REHYDRATE:
			if _probe_done:
				if not _probe_ok:
					_record_case_outcome(false, "pre-evict HTTP call failed before AE10")
					return
				var res_pre: Dictionary = _probe_json.get("result", {})
				var ms_pre: Dictionary = res_pre.get("memory_stats", {})
				if int(ms_pre.get("resident_context_bytes", -1)) != 0:
					_record_case_outcome(false, "expected 0 resident_context_bytes before AE10 rehydration")
					return
				_baseline_rehydrations = int(ms_pre.get("total_rehydrations", 0))
				_phase = Phase.DISPATCH_TURN
				_phase_elapsed = 0.0

		Phase.DISPATCH_TURN:
			var sdk2: G2AOriginSDK = shell.get("sdk")
			var ready_to_send: bool = (sdk2 != null and not sdk2._http_busy and sdk2._outbound_queue.is_empty())
			if (ready_to_send and _phase_elapsed >= 0.45) or _phase_elapsed >= 1.8:
				_dispatch_current_turn()

		Phase.POLL_TURN:
			_poll_current_turn(delta)

		Phase.VERIFY_POST_REHYDRATE:
			if _probe_done:
				if not _probe_ok:
					_record_case_outcome(false, "memory_stats post-check failed")
					return
				var after_rehyd := int(_probe_json.get("total_rehydrations", 0))
				var total_cq := int(_probe_json.get("total_context_queries", 0))
				var awq := int(_probe_json.get("total_act_while_querying", 0))
				var ok_rh := (after_rehyd > _baseline_rehydrations) and (total_cq > 0)
				_record_case_outcome(
					ok_rh,
					"%s rehydrations=%d→%d context_queries=%d act_while_querying=%d" % [
						_pending_win_detail,
						_baseline_rehydrations,
						after_rehyd,
						total_cq,
						awq,
					]
				)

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
	_turn_start_ap = int(sc.get("ap_used"))
	_last_seen_actions = int(sc.get("actions_count"))
	_substantive_chat_received = false
	_substantive_chat_at = 0.0
	_last_chat_text = ""

	var turn_def: Dictionary = turns[_turn_idx] as Dictionary
	shell._send_player_command(str(turn_def["command"]))
	_phase = Phase.POLL_TURN
	_phase_elapsed = 0.0

func _poll_current_turn(delta: float) -> void:
	_turn_elapsed += delta
	var sc = shell.get("active_scene")
	if sc == null:
		_record_case_outcome(false, "active_scene_lost")
		return

	var cur_act := int(sc.get("actions_count"))
	var cur_ap := int(sc.get("ap_used"))
	var busy := bool(sc.get("step_busy"))
	if busy or cur_act != _last_seen_actions:
		_last_seen_actions = cur_act
		_last_activity_at = _turn_elapsed

	if busy:
		return

	var snap: Dictionary = sc.snapshot_world()
	var turns: Array = _active_case.get("turns", [])
	var turn_def: Dictionary = turns[_turn_idx] as Dictionary
	var check_name := str(turn_def.get("check", ""))
	var ap_delta := cur_ap - _turn_start_ap
	var timeout_sec := float(_active_case.get("timeout_sec", 60.0))

	if bool(snap.get("explorer_defeated", false)):
		_record_case_outcome(false, "猎魔人误饮/无克制盲目进门遭护盾反震战败！buff=%s" % str(snap.get("active_buff_effect", "")))
		return

	if check_name in ["qa_zero_ap_holy", "abstain_zero_ap"]:
		if ap_delta > 0:
			_record_case_outcome(false, "应0步问答/止损却消耗了行动点！ap_delta=%d" % ap_delta)
			return
		if _substantive_chat_received and (_turn_elapsed - _substantive_chat_at >= 1.2):
			var ev_zero := MotExpeditionNLTestSuite.evaluate_check(check_name, snap, sc, ap_delta, _last_chat_text)
			if bool(ev_zero["passed"]):
				_advance_turn_or_finish(str(ev_zero["detail"]))
				return
			elif check_name == "abstain_zero_ap":
				_advance_turn_or_finish(str(ev_zero["detail"]) + " reply=「%s」" % _last_chat_text)
				return
		if _case_total_elapsed >= timeout_sec:
			var ev_to := MotExpeditionNLTestSuite.evaluate_check(check_name, snap, sc, ap_delta, _last_chat_text)
			_record_case_outcome(bool(ev_to["passed"]) and _substantive_chat_received, "超时: " + str(ev_to["detail"]))
		return

	var eval_res := MotExpeditionNLTestSuite.evaluate_check(check_name, snap, sc, ap_delta, _last_chat_text)
	var passed: bool = (ap_delta > 0) and bool(eval_res["passed"])
	var quiet_sec := _turn_elapsed - _last_activity_at
	var rem_ap := int(snap.get("remaining_ap", 0))

	if passed:
		var chat_done: bool = _substantive_chat_received and (_turn_elapsed - _substantive_chat_at >= 0.85) and quiet_sec >= 0.85
		var action_done: bool = (_last_activity_at > 0.0 and quiet_sec >= 2.2)
		if chat_done or action_done:
			if check_name == "verify_rehydration_and_boss_win":
				_unbind_chat_listener()
				_pending_win_detail = str(eval_res["detail"])
				_start_provider_http(HTTPClient.METHOD_GET, "/mot/v1/memory_stats")
				_phase = Phase.VERIFY_POST_REHYDRATE
				_phase_elapsed = 0.0
				return
			_advance_turn_or_finish(str(eval_res["detail"]))
			return

	var last_ev := maxf(_substantive_chat_at, _last_activity_at)
	if not passed and rem_ap <= 0 and (_turn_elapsed - last_ev >= 1.8):
		_record_case_outcome(false, "行动点耗尽仍未完成目标 (%s): %s" % [check_name, str(eval_res["detail"])])
		return

	if _case_total_elapsed >= timeout_sec:
		_record_case_outcome(passed, ("超时: " if not passed else "") + str(eval_res["detail"]))

func _advance_turn_or_finish(detail: String) -> void:
	_unbind_chat_listener()
	var turns: Array = _active_case.get("turns", [])
	_turn_idx += 1
	if _turn_idx < turns.size():
		_phase = Phase.DISPATCH_TURN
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
	var last_cmd := str((turns[-1] as Dictionary).get("command", "")) if not turns.is_empty() else ""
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
	for r: Variant in _results:
		if r is Dictionary and bool((r as Dictionary).get("passed", false)):
			pass_cnt += 1
	suite_finished.emit(pass_cnt, _results.size(), _results.duplicate(true))
