use super::*;

pub(crate) fn build_ext_json(ext: &BTreeMap<String, JsonObject>) -> JsonObject {
    let mut out = JsonObject::new();
    for (k, v) in ext {
        out.insert(k.clone(), JsonValue::Object(v.clone()));
    }
    out
}

pub(crate) fn build_digest_target(
    st: &InnerState,
    brief: &JsonObject,
    ext_json: &JsonObject,
) -> JsonValue {
    if ext_json.is_empty()
        && st.visual_ref.is_none()
        && st.audio_ref.is_none()
        && st.allowed_timeline_tags.is_none()
    {
        return JsonValue::Object(brief.clone());
    }
    let mut comb = JsonObject::new();
    comb.insert("brief".to_owned(), JsonValue::Object(brief.clone()));
    if !ext_json.is_empty() {
        comb.insert("ext".to_owned(), JsonValue::Object(ext_json.clone()));
    }
    if let Some(ref v) = st.visual_ref {
        comb.insert("visual".to_owned(), JsonValue::Object(v.clone()));
    }
    if let Some(ref a) = st.audio_ref {
        comb.insert("audio".to_owned(), JsonValue::Object(a.clone()));
    }
    if let Some(ref tags) = st.allowed_timeline_tags {
        comb.insert(
            "timelines".to_owned(),
            JsonValue::Array(tags.iter().map(|t| JsonValue::from(t.as_str())).collect()),
        );
    }
    JsonValue::Object(comb)
}

pub(crate) fn append_optional_sync_fields(
    st: &InnerState,
    frame: &mut JsonObject,
    ext_json: JsonObject,
) {
    if let Some(ref v) = st.visual_ref {
        frame.insert("visual_ref".to_owned(), JsonValue::Object(v.clone()));
    }
    if let Some(ref a) = st.audio_ref {
        frame.insert("audio_ref".to_owned(), JsonValue::Object(a.clone()));
    }
    if let Some(ref tags) = st.allowed_timeline_tags {
        frame.insert(
            "allowed_timeline_tags".to_owned(),
            JsonValue::Array(tags.iter().map(|t| JsonValue::from(t.as_str())).collect()),
        );
    }
    if !ext_json.is_empty() {
        frame.insert("extensions_data".to_owned(), JsonValue::Object(ext_json));
    }
}

pub(crate) fn store_ledger_reply(st: &mut InnerState, rep: OriginExecuteReply) {
    if !st.ledger.contains_key(&rep.execution_id) {
        st.ledger_order.push_back(rep.execution_id.clone());
    }
    st.ledger.insert(rep.execution_id.clone(), rep);
    let mut guard = st.ledger_order.len();
    while st.ledger.len() > MAX_EXECUTION_LEDGER && guard > 0 {
        guard -= 1;
        if let Some(oldest) = st.ledger_order.pop_front() {
            if st.in_flight.contains_key(&oldest) {
                st.ledger_order.push_back(oldest);
            } else {
                st.ledger.remove(&oldest);
                st.execution_fingerprints.remove(&oldest);
            }
        }
    }
}

pub(crate) fn drain_all_in_flight(
    st: &mut InnerState,
    reason: &str,
) -> Vec<Box<dyn FnOnce() + Send + 'static>> {
    let active: Vec<(String, Box<dyn FnOnce() + Send + 'static>)> =
        std::mem::take(&mut st.in_flight).into_iter().collect();
    let mut callbacks = Vec::with_capacity(active.len());
    for (exec_id, cb) in active {
        callbacks.push(cb);
        let rep = OriginExecuteReply {
            execution_id: exec_id,
            state: "cancelled".to_owned(),
            effect_summary: None,
            failure_reason: Some(reason.to_owned()),
        };
        store_ledger_reply(st, rep.clone());
        st.pending_settled.push(rep);
    }
    callbacks
}

pub(crate) fn parse_anchor_meters(anchor: &Option<String>) -> f64 {
    let Some(s) = anchor.as_deref() else {
        return 1e9;
    };
    let trimmed = s.trim();
    let Some(without_m) = trimmed.strip_suffix('m') else {
        return 1e9;
    };
    let tok = without_m.rsplit(' ').next().unwrap_or(without_m);
    tok.parse::<f64>()
        .ok()
        .filter(|d| d.is_finite())
        .unwrap_or(1e9)
}

pub(crate) fn prioritize_targets(raw: &[TargetCandidate]) -> Vec<TargetCandidate> {
    let mut dedup: BTreeMap<String, TargetCandidate> = BTreeMap::new();
    for t in raw {
        let replace = match dedup.get(&t.target_id) {
            None => true,
            Some(_) => t.readiness == "ready",
        };
        if replace {
            dedup.insert(t.target_id.clone(), t.clone());
        }
    }
    let mut ordered: Vec<TargetCandidate> = dedup.into_values().collect();
    ordered.sort_by(|a, b| {
        let a_al = if a.alert_tag.as_deref().unwrap_or("").is_empty() {
            1
        } else {
            0
        };
        let b_al = if b.alert_tag.as_deref().unwrap_or("").is_empty() {
            1
        } else {
            0
        };
        if a_al != b_al {
            return a_al.cmp(&b_al);
        }
        let a_pt = if a
            .player_anchor
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase()
            .contains("pointed")
        {
            0
        } else {
            1
        };
        let b_pt = if b
            .player_anchor
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase()
            .contains("pointed")
        {
            0
        } else {
            1
        };
        if a_pt != b_pt {
            return a_pt.cmp(&b_pt);
        }
        let a_rdy = if a.readiness == "ready" { 0 } else { 1 };
        let b_rdy = if b.readiness == "ready" { 0 } else { 1 };
        if a_rdy != b_rdy {
            return a_rdy.cmp(&b_rdy);
        }
        let d_diff = parse_anchor_meters(&a.actor_anchor) - parse_anchor_meters(&b.actor_anchor);
        if d_diff.abs() > 1e-6 {
            return d_diff
                .partial_cmp(&0.0)
                .unwrap_or(std::cmp::Ordering::Equal);
        }
        a.target_id.cmp(&b.target_id)
    });
    ordered.truncate(MAX_CANDIDATE_TARGETS);
    ordered
}

pub(crate) fn collect_view(
    modules: &BTreeMap<String, StateModule>,
) -> (JsonObject, BTreeMap<(String, String), ActiveMethodGrant>) {
    let mut brief = JsonObject::new();
    let mut grants: BTreeMap<(String, String), ActiveMethodGrant> = BTreeMap::new();
    for (name, m) in modules {
        brief.insert(name.clone(), JsonValue::Object((m.snapshot_fn)()));
        for g in (m.grants_fn)() {
            let key = (g.method_id.clone(), g.actor.clone());
            if let Some(prev) = grants.get_mut(&key) {
                let mut combined = prev.targets.clone();
                combined.extend(g.targets);
                let prioritized = prioritize_targets(&combined);
                let any_ready = prev.readiness == "ready"
                    || g.readiness == "ready"
                    || prioritized.iter().any(|t| t.readiness == "ready");
                *prev = ActiveMethodGrant {
                    method_id: g.method_id,
                    actor: g.actor,
                    readiness: if any_ready {
                        "ready".to_owned()
                    } else {
                        "staged".to_owned()
                    },
                    targets: prioritized,
                };
            } else {
                grants.insert(
                    key,
                    ActiveMethodGrant {
                        method_id: g.method_id,
                        actor: g.actor,
                        readiness: g.readiness,
                        targets: prioritize_targets(&g.targets),
                    },
                );
            }
        }
    }
    (brief, grants)
}
