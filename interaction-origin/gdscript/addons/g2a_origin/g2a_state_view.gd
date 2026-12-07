extends RefCounted
## Snapshot assembly and bounded target ordering, independent of transport state.

const MAX_CANDIDATE_TARGETS := 24

static func _parse_anchor_meters(anchor: Variant) -> float:
	var s := str(anchor).strip_edges()
	if not s.ends_with("m"):
		return 1e9
	var core := s.substr(0, s.length() - 1)
	var sp := core.rfind(" ")
	if sp >= 0:
		core = core.substr(sp + 1)
	return float(core) if core.is_valid_float() else 1e9

static func prioritize_targets(raw_targets: Array) -> Array:
	var dedup := {}
	for t in raw_targets:
		var tid := str(t.get("target_id", ""))
		if not dedup.has(tid) or str(t.get("readiness", "")) == "ready":
			dedup[tid] = t
	var ordered: Array = dedup.values()
	ordered.sort_custom(func(a: Dictionary, b: Dictionary) -> bool:
		var a_alert := 0 if str(a.get("alert_tag", "")) != "" else 1
		var b_alert := 0 if str(b.get("alert_tag", "")) != "" else 1
		if a_alert != b_alert:
			return a_alert < b_alert
		var a_pt := 0 if str(a.get("player_anchor", "")).to_lower().find("pointed") >= 0 else 1
		var b_pt := 0 if str(b.get("player_anchor", "")).to_lower().find("pointed") >= 0 else 1
		if a_pt != b_pt:
			return a_pt < b_pt
		var a_rdy := 0 if str(a.get("readiness", "")) == "ready" else 1
		var b_rdy := 0 if str(b.get("readiness", "")) == "ready" else 1
		if a_rdy != b_rdy:
			return a_rdy < b_rdy
		var d_diff := _parse_anchor_meters(a.get("actor_anchor", "")) - _parse_anchor_meters(b.get("actor_anchor", ""))
		if abs(d_diff) > 0.001:
			return d_diff < 0.0
		return str(a.get("target_id", "")) < str(b.get("target_id", ""))
	)
	return ordered.slice(0, MAX_CANDIDATE_TARGETS) if ordered.size() > MAX_CANDIDATE_TARGETS else ordered

static func merge_grant(grants: Dictionary, incoming: Dictionary) -> void:
	var key := "%s|%s" % [incoming["method_id"], incoming["actor"]]
	var inc_targets: Array = incoming.get("targets", [])
	if grants.has(key):
		var prev: Dictionary = grants[key]
		var combined: Array = prev.get("targets", []) + inc_targets
		var merged_targets := prioritize_targets(combined)
		var overall := "staged"
		if prev.get("readiness", "") == "ready" or incoming.get("readiness", "") == "ready":
			overall = "ready"
		else:
			for t in merged_targets:
				if str(t.get("readiness", "")) == "ready":
					overall = "ready"
					break
		grants[key] = {
			"method_id": incoming["method_id"], "actor": incoming["actor"],
			"readiness": overall, "targets": merged_targets,
		}
	else:
		grants[key] = {
			"method_id": incoming["method_id"], "actor": incoming["actor"],
			"readiness": incoming.get("readiness", "ready"), "targets": prioritize_targets(inc_targets),
		}

static func collect(modules: Dictionary) -> Dictionary:
	var brief := {}
	var grants := {}
	for mod_name in modules.keys():
		var mod: Dictionary = modules[mod_name]
		brief[mod_name] = mod["snapshot_fn"].call()
		for grant in mod["active_methods_fn"].call():
			merge_grant(grants, grant)
	return {"brief": brief, "grants": grants}
