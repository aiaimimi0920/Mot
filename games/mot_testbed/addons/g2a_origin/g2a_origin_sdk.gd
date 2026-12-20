class_name G2AOriginSDK
extends Node
## Tier 1 Interaction Origin SDK for Godot 4.x (G2A V0.0.1).
## Supports Signal-Snapshot Modules (e.g. wallet.gd / crafting.gd `signal changed` + `snapshot()`)
## and Embodied 3D/XR Spatial Dirty-Diffs, invoking domain effects directly without hotkey animation locks.
## Sends the FIFO over a persistent, non-blocking HTTPClient to preserve revision order.

const G2A_WIRE_VERSION := "0.0.1"
const MAX_CANDIDATE_TARGETS := 24
const MAX_EXECUTION_LEDGER := 512
const OUTBOUND_TIMEOUT_MS := 10000
const OUTBOUND_PUMP_LIMIT := 8
const G2AStepToken = preload("g2a_step_token.gd")
const G2ASchemaBuilder = preload("g2a_schema_builder.gd")
const LocalPairing = preload("g2a_local_pairing.gd")
const StateView = preload("g2a_state_view.gd")

@export var slot_id: String = "slot-companion"
@export_enum("companion", "independent_npc") var slot_role_kind: String = "companion"
@export_enum("player_metered", "developer_sponsored") var billing_mode: String = "player_metered"
@export var hub_origin_url: String = "http://127.0.0.1:19210"
@export var origin_token: String = ""
@export var room_id: String = ""
@export var faction_id: String = ""
@export var perception_radius: float = 15.0
@export var slot_disabled: bool = false
@export var max_sessions: int = 0
@export var shared_cooldown_ms: int = 0
@export var allowlisted_cores: PackedStringArray = PackedStringArray()
@export var allowlist_criteria_url: String = ""

signal ai_chat_delivered(audience: String, text: String)
signal outbound_outcome_unknown(operation: String, request_id: String)
signal outbound_accepted(operation: String, request_id: String, payload: Dictionary)
signal outbound_failed(operation: String, request_id: String, payload: Dictionary, http_status: int, transport_result: int)

var current_epoch: int = 1
var current_rev: int = 0
var sync_enabled: bool = true
var hub_pairing_trusted: bool = false
var hub_discovery_error: String = ""
var _discovery_blocked := false
var _pairing_required := false
var _offline_reported := false

var _capabilities: Dictionary = {}        # method_id -> Dictionary { def, effect_callable, readiness_callable }
var _actors: Dictionary = {}              # actor -> Variant (Node3D / RefCounted seat controller)
var _signal_modules: Dictionary = {}      # module_name -> Dictionary { snapshot_fn, active_methods_fn }
var _cold_catalog_modules: Dictionary = {} # slice_key -> Dictionary { title, description, tags, entries_fn }
var _extensions_data: Dictionary = {}     # extension_name -> Dictionary
var _visual_ref: Variant = null           # Optional Dictionary
var _audio_ref: Variant = null            # Optional Dictionary
var _hub_has_audio_ref: bool = false
var _allowed_timeline_tags: Variant = null # Optional Array[String]
var frames_synced: int = 0
var zero_change_skips: int = 0
var _invoking_effect_depth: int = 0
var _deferred_invoke_significant: bool = false
var _in_flight_steps: Dictionary = {}     # execution_id -> Callable (cancel_fn)
var _execution_ledger: Dictionary = {}    # execution_id -> Dictionary (OriginExecuteReply)
var _ledger_order: Array[String] = []
var _pending_settled: Array = []          # Array[Dictionary]
var _last_sent_methods: Dictionary = {}   # "method_id|actor" -> String (canonical JSON)
var _last_sent_brief_digest: String = ""
var _last_cap_payload: Variant = null

var _http := HTTPClient.new()
var _http_pumping := false
var _http_origin: Array = []
var _http_endpoint: Array = []
var _http_deadline_ms := 0
var _http_reused := false
var _http_request_sent := false
var _http_response_code := 0
var _http_response_length := -1
var _http_close_after_response := false
var _http_response_body := PackedByteArray()
var _http_busy: bool = false
var _outbound_queue: Array[Dictionary] = []
var _inflight_env: Variant = null
var _retry_attempts := 0
var _retry_after_ms := 0
var _retry_paused := false
var _building_recovery_batch := false
var _sync_suspended := false
var _delivery_needs_reconciliation := false

func _ready() -> void:
	_pump_outbound_queue()

func _process(_delta: float) -> void:
	_pump_outbound_queue()

func _exit_tree() -> void:
	if sync_enabled and not _offline_reported:
		report_player_presence(false, 0)

## One-step Godot 4 host bootstrap: discovers local Hub manifest (falling back to hub_origin_url),
## binds default companion/player subjects if unset, and publishes capabilities + initial baseline.
func start_quick_host(origin_execute_url: String = "pull://origin.execute") -> void:
	auto_discover_local_hub()
	if not _actors.has("companion"):
		bind_actor_subject("companion", self)
	if slot_role_kind != "independent_npc" and not _actors.has("player"):
		bind_actor_subject("player", self)
	publish_capabilities_and_baseline(origin_execute_url)

func _on_worker_completed(result: int, code: int, body: PackedByteArray) -> void:
	var finished_env = _inflight_env
	_inflight_env = null
	_http_busy = false
	if typeof(finished_env) != TYPE_DICTIONARY:
		return
	var response := G2AStrictJson.parse(body.get_string_from_utf8())
	var accepted: bool = result == HTTPRequest.RESULT_SUCCESS and code >= 200 and code < 300 and response["ok"] and typeof(response["data"]) == TYPE_DICTIONARY
	if accepted:
		var reply: Dictionary = response["data"]
		accepted = reply.get("g2a_version") == G2A_WIRE_VERSION and reply.get("request_id") == finished_env.get("request_id") and reply.get("acceptance") == "accepted" and reply.get("error") == null
	if not accepted:
		outbound_failed.emit(str(finished_env["operation"]), str(finished_env.get("request_id", "")), finished_env.get("payload", {}).duplicate(true), code, result)
		var operation := str(finished_env.get("operation", ""))
		if operation == "origin.sync" or operation == "origin.cold_sync":
			var pl: Dictionary = finished_env.get("payload", {})
			if int(pl.get("epoch", current_epoch)) < current_epoch:
				_pending_settled = pl.get("settled_executions", []) + _pending_settled
				return
			if operation == "origin.sync" and result == HTTPRequest.RESULT_SUCCESS \
					and (code == 409 or code == 404) and str(pl.get("mode", "")) == "delta":
				_recover_baseline(pl.get("settled_executions", []), _is_audio_clear(pl.get("audio_ref")))
				return
		_requeue_failed_request(finished_env)
		if finished_env.get("operation") == "origin.player_event":
			_delivery_needs_reconciliation = true
			outbound_outcome_unknown.emit("origin.player_event", str(finished_env.get("request_id", "")))
		return
	_retry_attempts = 0
	_retry_after_ms = 0
	outbound_accepted.emit(str(finished_env["operation"]), str(finished_env.get("request_id", "")), finished_env.get("payload", {}).duplicate(true))

func _requeue_failed_request(env: Dictionary) -> void:
	_outbound_queue.push_front(env)
	_retry_attempts += 1
	_retry_after_ms = Time.get_ticks_msec() + 1000 * _retry_attempts
	_retry_paused = _retry_attempts >= 3

func _recover_baseline(settled: Array, rejected_audio_clear: bool = false) -> void:
	_pending_settled = settled + _pending_settled
	var discarded_audio_clear := _discard_queued_syncs(true)
	# A same-epoch full sync omitting audio cannot replace a rejected/discarded clear.
	if _audio_ref == null and (rejected_audio_clear or discarded_audio_clear):
		_audio_ref = {}
		_hub_has_audio_ref = true
	var retained := _outbound_queue
	_outbound_queue = []
	_building_recovery_batch = true
	if _last_cap_payload != null:
		_post_to_hub("origin.capabilities", _last_cap_payload)
	if not _cold_catalog_modules.is_empty():
		publish_cold_catalog("full")
	flush_full_sync()
	_outbound_queue.append_array(retained)
	_building_recovery_batch = false
	_pump_outbound_queue()

func _discard_queued_syncs(discard_cold: bool = false) -> bool:
	var retained: Array[Dictionary] = []
	var discarded_audio_clear := false
	for env in _outbound_queue:
		if env.get("operation") == "origin.sync":
			var payload: Dictionary = env["payload"]
			_pending_settled.append_array(payload.get("settled_executions", []))
			if int(payload.get("epoch", 0)) == current_epoch and _is_audio_clear(payload.get("audio_ref")):
				discarded_audio_clear = true
		elif not discard_cold or env.get("operation") != "origin.cold_sync":
			retained.append(env)
	_outbound_queue = retained
	return discarded_audio_clear

func register_capability(def: Dictionary, effect_handler: Callable, readiness_check: Callable = Callable()) -> void:
	var copy_def := def.duplicate(true)
	if slot_role_kind == "independent_npc":
		var filtered: Array = []
		for a in copy_def.get("permitted_actors", []):
			if a != "player":
				filtered.append(a)
		copy_def["permitted_actors"] = filtered
	_capabilities[copy_def["method_id"]] = {
		"def": copy_def,
		"effect_handler": effect_handler,
		"readiness_check": readiness_check,
	}

func bind_actor_subject(actor: String, instance: Variant) -> void:
	_actors[actor] = instance

## A damaged sidecar blocks delivery; it never falls back to anonymous credentials.
func auto_discover_local_hub(require_pairing: bool = false) -> bool:
	_pairing_required = _pairing_required or require_pairing or hub_pairing_trusted
	var result := LocalPairing.discover(_pairing_required)
	if hub_pairing_trusted:
		origin_token = ""
	hub_pairing_trusted = false
	hub_discovery_error = str(result.get("error", ""))
	_discovery_blocked = not result["ok"] and (_pairing_required or not result.get("missing", false))
	if not result["ok"]:
		return false
	hub_origin_url = result["origin_url"]
	hub_pairing_trusted = result["paired"]
	if hub_pairing_trusted:
		_pairing_required = true
		origin_token = result["origin_token"]
	return true

## Connects directly to Godot feature modules exposing `signal changed` and `snapshot() -> Dictionary`.
func bind_state_module(module_name: String, snapshot_fn: Callable, active_methods_fn: Callable, source_obj: Object = null) -> void:
	_signal_modules[module_name] = {
		"snapshot_fn": snapshot_fn,
		"active_methods_fn": active_methods_fn,
	}
	if source_obj != null and source_obj.has_signal("changed"):
		source_obj.connect("changed", func(): notify_module_changed(module_name, true))

func notify_module_changed(module_name: String, significant_event: bool = false) -> void:
	if _signal_modules.has(module_name):
		if _invoking_effect_depth > 0:
			_deferred_invoke_significant = _deferred_invoke_significant or significant_event
		else:
			flush_dirty_sync(significant_event)

## Registers a cold/heavy data slice (e.g. monster codex, large warehouse inventory, crafting recipes)
## synced exclusively to the Local Hub (`origin.cold_sync`) without inflating `state_brief`.
func bind_cold_catalog_module(slice_key: String, title: String, description: String, tags: Array, entries_fn: Callable) -> void:
	var cleaned_key := slice_key.strip_edges()
	if cleaned_key == "":
		return
	_cold_catalog_modules[cleaned_key] = {
		"title": title,
		"description": description,
		"tags": tags.duplicate(),
		"entries_fn": entries_fn,
	}

func notify_cold_catalog_changed(slice_key: String) -> void:
	var cleaned_key := slice_key.strip_edges()
	if _cold_catalog_modules.has(cleaned_key):
		publish_cold_catalog("upsert", [cleaned_key])

func publish_cold_catalog(mode: String = "full", target_slice_keys: Array = []) -> void:
	if _cold_catalog_modules.is_empty():
		return
	var keys: Array = target_slice_keys if not target_slice_keys.is_empty() else _cold_catalog_modules.keys()
	var slices_payload: Dictionary = {}
	for raw_k in keys:
		var k := str(raw_k).strip_edges()
		if not _cold_catalog_modules.has(k):
			continue
		var mod: Dictionary = _cold_catalog_modules[k]
		var entries_fn: Callable = mod["entries_fn"]
		var entries_val: Variant = entries_fn.call() if entries_fn.is_valid() else []
		var entries_arr: Array = entries_val if typeof(entries_val) == TYPE_ARRAY else []
		slices_payload[k] = {
			"slice_key": k,
			"title": str(mod.get("title", k)),
			"description": str(mod.get("description", "")),
			"tags": mod.get("tags", []).duplicate(),
			"entries": entries_arr.duplicate(true),
		}
	if slices_payload.is_empty() and mode != "full":
		return
	_post_to_hub("origin.cold_sync", {
		"slot_id": slot_id,
		"epoch": current_epoch,
		"mode": mode,
		"slices": slices_payload,
	})

func attach_extension_data(extension_name: String, data: Dictionary, flush: bool = false) -> void:
	_extensions_data[extension_name] = data.duplicate(true)
	if flush:
		flush_dirty_sync(false)

func attach_visual_frame(visual_ref: Dictionary, flush: bool = false) -> void:
	_visual_ref = visual_ref.duplicate(true)
	if flush:
		flush_dirty_sync(false)

func attach_audio_segment(audio_ref: Dictionary, flush: bool = false) -> void:
	# Explicit {} clears the Hub's previous reference; omission leaves it unchanged.
	if audio_ref.is_empty():
		if _hub_has_audio_ref or (_audio_ref is Dictionary and not _is_audio_clear(_audio_ref)):
			_audio_ref = {}
		else:
			_audio_ref = null
	else:
		_audio_ref = audio_ref.duplicate(true)
		_hub_has_audio_ref = true
	if flush:
		flush_dirty_sync(false)

func set_allowed_timeline_tags(tags: Array, flush: bool = false) -> void:
	_allowed_timeline_tags = tags.duplicate()
	if flush:
		flush_dirty_sync(true)

func publish_capabilities_and_baseline(origin_execute_url: String = "") -> void:
	var ids := _capabilities.keys()
	ids.sort()
	var defs: Array = []
	for mid in ids:
		defs.append(_capabilities[mid]["def"])
	var cap_digest := G2AJcs.compute_sha256("g2a.cap.v1", defs)
	if cap_digest == "":
		push_error("G2A refused invalid capability JSON")
		return
	var cap_payload := {
		"slot_id": slot_id,
		"role_kind": slot_role_kind,
		"billing_mode": billing_mode,
		"origin_execute_url": origin_execute_url,
		"capability_table_digest": cap_digest,
		"capabilities": defs,
	}
	if slot_disabled:
		cap_payload["disabled"] = true
	if max_sessions > 0:
		cap_payload["max_sessions"] = max_sessions
	if shared_cooldown_ms > 0:
		cap_payload["shared_cooldown_ms"] = shared_cooldown_ms
	if not allowlisted_cores.is_empty():
		var cores_arr: Array = []
		for c in allowlisted_cores:
			cores_arr.append(c)
		cap_payload["allowlisted_cores"] = cores_arr
	if allowlist_criteria_url != "":
		cap_payload["allowlist_criteria_url"] = allowlist_criteria_url
	if room_id != "":
		cap_payload["room_id"] = room_id
	if faction_id != "":
		cap_payload["faction_id"] = faction_id
	_last_cap_payload = cap_payload.duplicate(true)
	_post_to_hub("origin.capabilities", cap_payload)
	if not _cold_catalog_modules.is_empty():
		publish_cold_catalog("full")
	flush_full_sync()

func advance_epoch() -> void:
	_sync_suspended = true
	for exec_id in _in_flight_steps.keys():
		cancel_in_flight_step(exec_id)
	_sync_suspended = false
	_discard_queued_syncs(true)
	current_epoch += 1
	current_rev = 0
	_deferred_invoke_significant = false
	_audio_ref = null
	_hub_has_audio_ref = false
	_last_sent_methods.clear()
	_last_sent_brief_digest = ""
	if not _cold_catalog_modules.is_empty():
		publish_cold_catalog("full")
	flush_full_sync()

func report_player_command(command_text: String, request_id: String = "") -> bool:
	flush_dirty_sync(true)
	return _post_to_hub("origin.player_event", {
		"slot_id": slot_id,
		"kind": "player_command",
		"text": command_text,
	}, request_id)

func report_player_presence(online: bool, remaining_online_humans: int = 0) -> void:
	_offline_reported = not online and remaining_online_humans == 0
	sync_enabled = online or remaining_online_humans > 0
	_post_to_hub("origin.player_event", {
		"slot_id": slot_id,
		"kind": "presence_changed",
		"online": online,
		"remaining_online_humans": remaining_online_humans,
	})

func report_emergency_stop() -> void:
	for exec_id in _in_flight_steps.keys():
		cancel_in_flight_step(exec_id)
	_post_to_hub("origin.player_event", {
		"slot_id": slot_id,
		"kind": "emergency_stop",
	})

func report_queue_approval(session_id: String, queue_id: String, queue_digest: String, fingerprint: String, approved: bool) -> void:
	_post_to_hub("origin.player_event", {
		"slot_id": slot_id,
		"kind": "queue_approval",
		"session_id": session_id,
		"queue_id": queue_id,
		"queue_digest": queue_digest,
		"fingerprint": fingerprint,
		"approved": approved,
	})

func report_npc_host_handoff(new_player_id: String) -> void:
	if slot_role_kind != "independent_npc" or billing_mode != "player_metered":
		push_error("G2A: report_npc_host_handoff requires player_metered independent_npc slot")
		return
	var cleaned := new_player_id.strip_edges()
	if cleaned == "":
		return
	for exec_id in _in_flight_steps.keys():
		cancel_in_flight_step(exec_id)
	sync_enabled = true
	_post_to_hub("origin.player_event", {
		"slot_id": slot_id,
		"kind": "host_handoff",
		"new_player_id": cleaned,
	})

func flush_dirty_sync(significant_event: bool = false) -> bool:
	if _sync_suspended or (not sync_enabled and _pending_settled.is_empty()):
		return false
	_resume_outbound()
	if current_rev == 0:
		flush_full_sync()
		return current_rev != 0
	var view := _collect_current_view()
	var brief: Dictionary = view["brief"]
	var grants: Dictionary = view["grants"]
	var brief_digest := _digest_sync_brief(brief)
	if brief_digest.is_empty():
		return false
	var upserted: Array = []
	var removed: Array = []
	var current_serialized: Dictionary = {}

	for k in grants:
		# A grant sits two levels down in origin.sync: payload -> upserted_methods -> grant.
		var canon := G2AJcs.canonicalize(grants[k], 2)
		if canon.is_empty():
			return false
		current_serialized[k] = canon
		if not _last_sent_methods.has(k) or _last_sent_methods[k] != canon:
			upserted.append(grants[k])
	for old_k in _last_sent_methods:
		if not current_serialized.has(old_k):
			var parts := str(old_k).split("|", true, 1)
			removed.append({"method_id": parts[0], "actor": parts[1]})

	if brief_digest == _last_sent_brief_digest and upserted.is_empty() and removed.is_empty() and _pending_settled.is_empty():
		zero_change_skips += 1
		_deferred_invoke_significant = false
		return false

	var prev_rev := current_rev
	if not _validate_sync_envelope_fields(current_rev + 1) or not G2AStrictJson.is_json_value(prev_rev):
		return false
	var delta_frame := {
		"slot_id": slot_id,
		"epoch": current_epoch,
		"rev": current_rev + 1,
		"base_rev": prev_rev,
		"mode": "delta",
		"significant_event": significant_event or _deferred_invoke_significant,
		"state_brief": brief,
		"upserted_methods": upserted,
		"removed_methods": removed,
		"settled_executions": _pending_settled,
	}
	return _enqueue_sync_frame(delta_frame, brief, brief_digest, current_serialized)

func flush_full_sync() -> void:
	if _sync_suspended:
		return
	var view := _collect_current_view()
	var brief: Dictionary = view["brief"]
	var grants: Dictionary = view["grants"]
	var brief_digest := _digest_sync_brief(brief)
	if brief_digest.is_empty() or not _validate_sync_envelope_fields(current_rev + 1):
		return
	var current_serialized := {}
	for k in grants:
		var canonical := G2AJcs.canonicalize(grants[k], 2)
		if canonical.is_empty():
			return
		current_serialized[k] = canonical
	var full_frame := {
		"slot_id": slot_id,
		"epoch": current_epoch,
		"rev": current_rev + 1,
		"mode": "full",
		"significant_event": true,
		"state_brief": brief,
		"upserted_methods": grants.values(),
		"removed_methods": [],
		"settled_executions": _pending_settled,
	}
	_enqueue_sync_frame(full_frame, brief, brief_digest, current_serialized)

static func _is_audio_clear(value: Variant) -> bool:
	return value is Dictionary and (value as Dictionary).is_empty()

func _digest_sync_brief(brief: Dictionary) -> String:
	if _extensions_data.is_empty() and _visual_ref == null and _audio_ref == null and _allowed_timeline_tags == null:
		return G2AJcs.compute_sha256("g2a.brief.v1", brief, 1)
	# All optional wire fields share the same depth as in this digest document.
	return G2AJcs.compute_sha256("g2a.brief.v1", {
		"brief": brief, "ext": _extensions_data, "visual": _visual_ref,
		"audio": _audio_ref, "timelines": _allowed_timeline_tags,
	})

func _validate_sync_envelope_fields(next_rev: int) -> bool:
	return (G2AStrictJson.is_json_value(slot_id)
		and G2AStrictJson.is_json_value(current_epoch)
		and G2AStrictJson.is_json_value(next_rev)
		and G2AStrictJson.is_json_value(_pending_settled, 1))

## Only the full/delta builders call this, after validating at wire depth.
## The queue still takes a deep copy so producer edits cannot mutate a retry.
func _enqueue_sync_frame(frame: Dictionary, brief: Dictionary, brief_digest: String, serialized_methods: Dictionary) -> bool:
	if _visual_ref != null:
		frame["visual_ref"] = _visual_ref
	if _audio_ref != null:
		frame["audio_ref"] = _audio_ref
	if _allowed_timeline_tags != null:
		frame["allowed_timeline_tags"] = _allowed_timeline_tags
	if not _extensions_data.is_empty():
		frame["extensions_data"] = _extensions_data
	# Commit local bookkeeping only once the frame is queued, before pumping
	# transport callbacks that could re-enter sync or add another change.
	if not _enqueue_validated_payload("origin.sync", frame, false):
		return false
	_pending_settled = []
	current_rev = frame["rev"]
	frames_synced += 1
	_last_sent_brief_digest = brief_digest
	_last_sent_methods = serialized_methods
	_deferred_invoke_significant = false
	if _is_audio_clear(frame.get("audio_ref")):
		_audio_ref = null
		_hub_has_audio_ref = false
		_last_sent_brief_digest = _digest_sync_brief(brief)
	_resume_outbound()
	return true

func _store_ledger_reply(rep: Dictionary) -> void:
	var eid: String = rep["execution_id"]
	if not _execution_ledger.has(eid):
		_ledger_order.append(eid)
	_execution_ledger[eid] = rep
	var guard := _ledger_order.size()
	while _execution_ledger.size() > MAX_EXECUTION_LEDGER and guard > 0:
		guard -= 1
		var oldest := _ledger_order.pop_front()
		if _in_flight_steps.has(oldest):
			_ledger_order.append(oldest)
		else:
			_execution_ledger.erase(oldest)

## Handles `origin.execute` (`invoke` / `cancel` / `deliver_chat`) directly on the game thread.
func validate_origin_execute(req: Variant) -> String:
	var error := G2ARequestValidation.execute_error(req, slot_id, _capabilities)
	if error != "":
		return error
	if int(req["epoch"]) != current_epoch:
		return "stale_context"
	if req["kind"] == "invoke":
		var reg: Dictionary = _capabilities.get(req["method_id"], {})
		if reg.is_empty() or not _actors.has(req["actor"]):
			return "invalid_arguments"
		if not reg["def"].get("permitted_actors", []).has(req["actor"]):
			return "permission_denied"
	return ""

func handle_origin_execute(req: Dictionary) -> Dictionary:
	var validation_error := validate_origin_execute(req)
	if validation_error != "":
		return {"execution_id": str(req.get("execution_id", "")), "state": "failed", "failure_reason": validation_error}
	var exec_id: String = req["execution_id"]
	var kind: String = req["kind"]
	if kind == "cancel":
		return cancel_in_flight_step(exec_id)
	if _execution_ledger.has(exec_id):
		return _execution_ledger[exec_id].duplicate(true)
	if kind == "deliver_chat":
		var args: Dictionary = req.get("args", {})
		var chat_reply := {"execution_id": exec_id, "state": "succeeded"}
		_store_ledger_reply(chat_reply)
		emit_signal("ai_chat_delivered", str(args.get("audience", "player_only")), str(args.get("text", "")))
		return chat_reply

	var actor: String = req["actor"]
	var reg: Dictionary = _capabilities[req["method_id"]]
	var step_args: Dictionary = req["args"]
	if _in_flight_steps.size() >= MAX_EXECUTION_LEDGER:
		return {"execution_id": exec_id, "state": "failed", "failure_reason": "resource_limit"}
	_in_flight_steps[exec_id] = Callable()
	var exec_rep := {"execution_id": exec_id, "state": "executing"}
	_store_ledger_reply(exec_rep)
	_invoking_effect_depth += 1
	var outcome: Dictionary = reg["effect_handler"].call(actor, _actors[actor], step_args, exec_id)
	_invoking_effect_depth -= 1
	var state: String = outcome.get("state", "succeeded")
	if not _in_flight_steps.has(exec_id):
		var settled: Dictionary = _execution_ledger.get(exec_id, {"execution_id": exec_id, "state": "cancelled"})
		var late_cancel: Callable = outcome.get("cancel_fn", Callable())
		if state == "executing" and settled["state"] == "cancelled" and late_cancel.is_valid():
			late_cancel.call()
		if _invoking_effect_depth == 0:
			# A re-entrant settlement may have synced before the handler's last change.
			call_deferred("flush_dirty_sync", false)
		return settled.duplicate(true)
	if state == "executing":
		_in_flight_steps[exec_id] = outcome.get("cancel_fn", Callable())
		# Settlement (or an explicit flush) publishes the state and significance.
		return exec_rep

	_in_flight_steps.erase(exec_id)
	var rep := {
		"execution_id": exec_id,
		"state": state,
	}
	if outcome.has("effect_summary"):
		rep["effect_summary"] = outcome["effect_summary"]
	if outcome.has("failure_reason"):
		rep["failure_reason"] = outcome["failure_reason"]
	_store_ledger_reply(rep)
	call_deferred("flush_dirty_sync", false)
	return rep

func complete_step(execution_id: String, succeeded: bool, effect_summary: Dictionary = {}, failure_reason: String = "") -> void:
	complete_steps_batch([{
		"execution_id": execution_id,
		"succeeded": succeeded,
		"effect_summary": effect_summary,
		"failure_reason": failure_reason,
	}])

func is_step_in_flight(execution_id: String) -> bool:
	return _in_flight_steps.has(execution_id)

func create_step_token(execution_id: String) -> G2AStepToken:
	return G2AStepToken.new(self, execution_id)

static func schema_builder(allow_additional: bool = false) -> G2ASchemaBuilder:
	return G2ASchemaBuilder.new(allow_additional)

static func immediate_succeeded(effect_summary: Dictionary = {}) -> Dictionary:
	return {"state": "succeeded", "effect_summary": effect_summary}

static func immediate_failed(reason: String) -> Dictionary:
	return {"state": "failed", "failure_reason": reason}

static func started_executing(cancel_fn: Callable = Callable()) -> Dictionary:
	return {"state": "executing", "cancel_fn": cancel_fn}

## Atomically settles multiple sustained steps and coalesces them into a single `origin.sync` delta frame.
func complete_steps_batch(items: Array) -> int:
	var settled_count := 0
	for item in items:
		var eid := str(item.get("execution_id", ""))
		if not _in_flight_steps.has(eid):
			continue
		_in_flight_steps.erase(eid)
		var ok := bool(item.get("succeeded", true))
		var rep: Dictionary = {
			"execution_id": eid,
			"state": "succeeded" if ok else "failed",
		}
		var sum: Dictionary = item.get("effect_summary", {})
		var reason := str(item.get("failure_reason", ""))
		if not sum.is_empty():
			rep["effect_summary"] = sum
		if reason != "":
			rep["failure_reason"] = reason
		_store_ledger_reply(rep)
		_pending_settled.append(rep)
		settled_count += 1
	if settled_count > 0:
		flush_dirty_sync(false)
	return settled_count

func cancel_in_flight_step(execution_id: String) -> Dictionary:
	if _in_flight_steps.has(execution_id):
		var cancel_fn: Callable = _in_flight_steps[execution_id]
		_in_flight_steps.erase(execution_id)
		var rep := {"execution_id": execution_id, "state": "cancelled", "failure_reason": "cancelled_by_hub"}
		_store_ledger_reply(rep)
		_pending_settled.append(rep)
		if cancel_fn.is_valid():
			cancel_fn.call()
		flush_dirty_sync(false)
		return rep
	if _execution_ledger.has(execution_id):
		return _execution_ledger[execution_id].duplicate(true)
	var canceled := {"execution_id": execution_id, "state": "cancelled"}
	_store_ledger_reply(canceled)
	return canceled

static func _parse_anchor_meters(anchor: Variant) -> float:
	return StateView._parse_anchor_meters(anchor)

static func _prioritize_targets(raw_targets: Array) -> Array:
	return StateView.prioritize_targets(raw_targets)

static func _merge_grant(grants: Dictionary, incoming: Dictionary) -> void:
	StateView.merge_grant(grants, incoming)

func _collect_current_view() -> Dictionary:
	return StateView.collect(_signal_modules)

func _post_to_hub(operation: String, payload: Dictionary, request_id: String = "") -> bool:
	if not _discovery_blocked and not G2AStrictJson.is_json_value(payload):
		push_error("G2A refused non-JSON outbound payload")
		return false
	return _enqueue_validated_payload(operation, payload, true, request_id)

func _enqueue_validated_payload(operation: String, payload: Dictionary, pump: bool = true, request_id: String = "") -> bool:
	if _discovery_blocked:
		outbound_failed.emit(operation, request_id, payload.duplicate(true), 0, ERR_UNAUTHORIZED)
		return false
	var env := {
		"g2a_version": G2A_WIRE_VERSION,
		"request_id": request_id if not request_id.is_empty() else "gd-%d-%d" % [Time.get_ticks_usec(), _outbound_queue.size()],
		"timestamp_ms": int(Time.get_unix_time_from_system() * 1000.0),
		"operation": operation,
		"payload": payload.duplicate(true),
		"extensions": {},
	}
	_outbound_queue.append(env)
	if pump:
		_resume_outbound()
	return true

func _resume_outbound() -> void:
	if _delivery_needs_reconciliation:
		return
	if _retry_paused:
		_retry_paused = false
		_retry_attempts = 0
	_pump_outbound_queue()

func player_event_delivery_needs_reconciliation() -> bool:
	return _delivery_needs_reconciliation

## Call only after reconciling an uncertain player event. Never silently replay it.
func resume_outbound_delivery(retry_uncertain_event: bool) -> void:
	if _delivery_needs_reconciliation:
		if not retry_uncertain_event and not _outbound_queue.is_empty():
			_outbound_queue.pop_front()
		_delivery_needs_reconciliation = false
	_resume_outbound()

func _pump_outbound_queue() -> void:
	if not is_inside_tree() or _http_pumping:
		return
	_http_pumping = true
	for _i in range(OUTBOUND_PUMP_LIMIT):
		if not is_inside_tree():
			break
		if not _http_busy:
			if _building_recovery_batch or _discovery_blocked or _outbound_queue.is_empty() \
					or _retry_paused or _delivery_needs_reconciliation or Time.get_ticks_msec() < _retry_after_ms:
				break
			_begin_outbound_request()
		if _http_busy and not _advance_outbound_request():
			break
	_http_pumping = false

## Returns [scheme, host, port, base_path]; an empty result rejects the URL.
static func _parse_origin_endpoint(url: String) -> Array:
	var split := url.find("://")
	if split < 0 or url.contains("?") or url.contains("#"):
		return []
	var scheme := url.left(split).to_lower()
	if scheme != "http" and scheme != "https":
		return []
	for i in range(url.length()):
		if url.unicode_at(i) <= 32 or url.unicode_at(i) == 127:
			return []
	var remainder := url.substr(split + 3)
	var slash := remainder.find("/")
	var authority := remainder if slash < 0 else remainder.left(slash)
	if authority.contains("@") or authority.contains("\\"):
		return []
	var host := authority
	var port_text := ""
	var has_port := false
	if authority.begins_with("["):
		var closing := authority.find("]")
		if closing < 0:
			return []
		host = authority.substr(1, closing - 1)
		var suffix := authority.substr(closing + 1)
		if not suffix.is_empty():
			if not suffix.begins_with(":"):
				return []
			has_port = true
			port_text = suffix.substr(1)
	elif authority.contains(":"):
		var colon := authority.find(":")
		host = authority.left(colon)
		has_port = true
		port_text = authority.substr(colon + 1)
	if host.is_empty():
		return []
	var port := 443 if scheme == "https" else 80
	if has_port:
		if port_text.is_empty() or port_text.length() > 5:
			return []
		for i in range(port_text.length()):
			if port_text.unicode_at(i) < 48 or port_text.unicode_at(i) > 57:
				return []
		port = port_text.to_int()
		if port <= 0 or port > 65535:
			return []
	var base_path := "" if slash < 0 else remainder.substr(slash).trim_suffix("/")
	return [scheme, host.to_lower(), port, base_path]

func _begin_outbound_request() -> void:
	_inflight_env = _outbound_queue.pop_front()
	_http_busy = true
	_http_deadline_ms = Time.get_ticks_msec() + OUTBOUND_TIMEOUT_MS
	_http_request_sent = false
	_http_response_code = 0
	_http_response_length = -1
	_http_close_after_response = false
	_http_response_body = PackedByteArray()
	_http_endpoint = _parse_origin_endpoint(hub_origin_url)
	if _http_endpoint.is_empty():
		_fail_outbound_transport(HTTPRequest.RESULT_REQUEST_FAILED)
		return
	var origin := _http_endpoint.slice(0, 3)
	_http_reused = _http_origin == origin and _http.get_status() == HTTPClient.STATUS_CONNECTED
	if not _http_reused:
		_connect_outbound()

func _connect_outbound() -> void:
	_http.close()
	_http_origin = _http_endpoint.slice(0, 3)
	var tls_options := TLSOptions.client() if _http_origin[0] == "https" else null
	if _http.connect_to_host(str(_http_origin[1]), int(_http_origin[2]), tls_options) != OK:
		_fail_outbound_transport(HTTPRequest.RESULT_CANT_CONNECT)

func _send_outbound_request() -> void:
	var peer := _http.get_connection() as StreamPeerTCP
	if peer != null:
		peer.set_no_delay(true)
	var headers := PackedStringArray(["Content-Type: application/json"])
	if origin_token != "":
		headers.append("Authorization: Bearer " + origin_token)
	_http_request_sent = true
	if _http.request(
		HTTPClient.METHOD_POST,
		str(_http_endpoint[3]) + "/g2a/v1/origin",
		headers,
		JSON.stringify(_inflight_env, "", true, true)
	) != OK:
		_handle_outbound_disconnect()

func _advance_outbound_request() -> bool:
	if Time.get_ticks_msec() >= _http_deadline_ms:
		_fail_outbound_transport(HTTPRequest.RESULT_TIMEOUT)
		return true
	var before := _http.get_status()
	var poll_result := _http.poll()
	var state := _http.get_status()
	if not _http_request_sent and state == HTTPClient.STATUS_CONNECTED:
		_send_outbound_request()
		return true
	if _http_request_sent and _http_response_code == 0 and _http.has_response():
		_http_response_code = _http.get_response_code()
		_http_response_length = _http.get_response_body_length()
		for header in _http.get_response_headers():
			if header.to_lower().begins_with("connection:") \
					and "close" in header.substr(11).to_lower().replace(" ", "").split(","):
				_http_close_after_response = true
	if state == HTTPClient.STATUS_BODY:
		var chunk := _http.read_response_body_chunk()
		_http_response_body.append_array(chunk)
		state = _http.get_status()
		if state == HTTPClient.STATUS_BODY:
			return not chunk.is_empty()
	if _http_response_code != 0:
		if state == HTTPClient.STATUS_CONNECTED or state == HTTPClient.STATUS_DISCONNECTED:
			if _http_response_length >= 0 and _http_response_body.size() != _http_response_length:
				_fail_outbound_transport(HTTPRequest.RESULT_CHUNKED_BODY_SIZE_MISMATCH)
			else:
				if _http_close_after_response:
					_http.close()
				_on_worker_completed(HTTPRequest.RESULT_SUCCESS, _http_response_code, _http_response_body)
			return true
	if state == HTTPClient.STATUS_DISCONNECTED or state == HTTPClient.STATUS_CONNECTION_ERROR:
		_handle_outbound_disconnect()
		return true
	if poll_result != OK or state == HTTPClient.STATUS_CANT_CONNECT \
			or state == HTTPClient.STATUS_CANT_RESOLVE or state == HTTPClient.STATUS_TLS_HANDSHAKE_ERROR:
		_fail_outbound_transport(HTTPRequest.RESULT_CANT_CONNECT)
		return true
	return before != state

func _handle_outbound_disconnect() -> void:
	# After a player event was written, a lost reply doesn't prove it was not
	# applied. Reconnect transparently only if its send has not started.
	if _http_reused and _http_response_code == 0 and (not _http_request_sent \
			or _inflight_env.get("operation") != "origin.player_event"):
		_http_reused = false
		_http_request_sent = false
		_connect_outbound()
	else:
		_fail_outbound_transport(HTTPRequest.RESULT_CONNECTION_ERROR)

func _fail_outbound_transport(result: int) -> void:
	_http.close()
	_on_worker_completed(result, _http_response_code, PackedByteArray())
