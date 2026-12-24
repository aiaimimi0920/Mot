//! Bounded historical observations from public projection changes, not state reconstruction.
use crate::provider::memory_observation::entity_identity;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet, VecDeque};

const MAX_DELTA_BYTES: usize = 480;
const MAX_FRAGMENTS: usize = 8;
const MAX_FRAGMENT_NODES: usize = 96;
pub(super) const OBSERVATION_WINDOW: usize = 32;
const REFRESH_WINDOW: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    Discovery,
    Refresh,
}

fn entity_field(item: &Value) -> Option<&str> {
    let fields = item.as_object()?;
    if fields.get("id").is_some_and(|v| entity_identity("id", v)) {
        return Some("id");
    }
    let mut identities = fields.iter().filter(|(k, v)| entity_identity(k, v));
    let (key, _) = identities.next()?;
    identities.next().is_none().then_some(key)
}

fn keyed_array_delta(
    previous: &[Value],
    current: &[Value],
    depth: usize,
    key: &str,
    change: Change,
) -> Option<Value> {
    let identity = |item: &Value| {
        let id = item.get(key)?;
        entity_identity(key, id).then(|| id.to_string())
    };
    let mut before = HashMap::new();
    for item in previous {
        if identity(item).is_none_or(|id| before.insert(id, item).is_some()) {
            return None;
        }
    }
    let mut present = HashSet::new();
    let mut discovered = Vec::new();
    for item in current {
        let id = identity(item)?;
        if !present.insert(id.clone()) {
            return None; // An ambiguous ID cannot anchor an observation.
        }
        let delta = match before.get(&id) {
            Some(prior) => extract(prior, item, depth + 1, change)
                .map(|delta| retain_identity(delta, item, key)),
            None if depth < 5 && change == Change::Discovery => Some(item.clone()),
            None => None,
        };
        if let Some(delta) = delta {
            discovered.push(delta);
        }
    }
    (!discovered.is_empty()).then_some(Value::Array(discovered))
}

fn extract(prev: &Value, curr: &Value, depth: usize, change: Change) -> Option<Value> {
    if prev == curr || depth > 5 {
        return None;
    }
    match (prev, curr) {
        (Value::Null, Value::Object(cm)) if !cm.is_empty() && change == Change::Discovery => {
            Some(curr.clone())
        }
        (Value::Object(pm), Value::Object(cm)) => {
            if cm.len() < pm.len() || pm.keys().any(|k| !cm.contains_key(k)) {
                return None;
            }
            if cm.len() > pm.len() && cm.len() <= 10 {
                if change != Change::Discovery {
                    return None;
                }
                let has_new_evidence = cm
                    .keys()
                    .any(|key| !is_telemetry(key) && !pm.contains_key(key));
                return has_new_evidence.then(|| {
                    Value::Object(
                        cm.iter()
                            .filter(|(key, _)| !is_telemetry(key))
                            .map(|(key, value)| (key.clone(), value.clone()))
                            .collect(),
                    )
                });
            }
            let identity = entity_field(curr);
            let same_entity = identity.is_some_and(|key| pm.get(key) == cm.get(key));
            if change == Change::Refresh && identity.is_some() && !same_entity {
                return None;
            }
            let mut out = Map::new();
            for (key, value) in cm {
                if is_telemetry(key) {
                    continue;
                }
                let discovered = match pm.get(key) {
                    // Track changing visible values of a known object, not
                    // unrelated top-level telemetry, and never record null as a value.
                    Some(previous)
                        if change == Change::Refresh
                            && same_entity
                            && previous != value
                            && (previous.is_null() || public_scalar(previous))
                            && public_scalar(value) =>
                    {
                        Some(value.clone())
                    }
                    Some(previous) => extract(previous, value, depth + 1, change),
                    None => (change == Change::Discovery).then(|| value.clone()),
                };
                if let Some(discovered) = discovered {
                    out.insert(key.clone(), discovered);
                }
            }
            if out.is_empty() {
                return None;
            }
            let delta = Value::Object(out);
            Some(match identity {
                Some(key) => retain_identity(delta, curr, key),
                None => delta,
            })
        }
        (Value::Array(pa), Value::Array(ca)) if pa.len() <= 64 && ca.len() <= 64 => {
            if let Some(field) = ca.first().and_then(entity_field) {
                return keyed_array_delta(pa, ca, depth, field, change);
            }
            // Legacy fixed-shape arrays without IDs can keep their existing
            // behavior, but never align positions across different lengths.
            if pa.len() != ca.len() || change == Change::Refresh {
                return None;
            }
            let items: Vec<_> = pa
                .iter()
                .zip(ca)
                .filter_map(|(p, c)| extract(p, c, depth + 1, change))
                .take(5)
                .collect();
            (!items.is_empty() && items.len() <= 4).then_some(Value::Array(items))
        }
        _ => None,
    }
}

fn is_telemetry(field: &str) -> bool {
    matches!(field, "last_feedback" | "ui_status" | "timestamp_ms")
}

fn public_scalar(value: &Value) -> bool {
    matches!(value, Value::Bool(_) | Value::Number(_) | Value::String(_))
}

fn retain_identity(mut delta: Value, entity: &Value, key: &str) -> Value {
    delta
        .as_object_mut()
        .expect("an identified entity has an object delta")
        .entry(key)
        .or_insert_with(|| entity[key].clone());
    delta
}

fn wrapped(mut value: Value, path: &[&str]) -> Value {
    for &key in path.iter().rev() {
        value = Value::Object(Map::from_iter([(key.to_owned(), value)]));
    }
    value
}

fn fitting(value: Value, path: &[&str]) -> Option<Value> {
    let value = wrapped(value, path);
    (value.to_string().len() <= MAX_DELTA_BYTES).then_some(value)
}

fn split_delta<'a>(
    delta: &'a Value,
    path: &mut Vec<&'a str>,
    remaining: &mut usize,
    out: &mut Vec<Value>,
) {
    if *remaining == 0 || path.len() > 5 || out.len() == MAX_FRAGMENTS {
        return;
    }
    *remaining -= 1;
    if let Some(value) = fitting(delta.clone(), path) {
        out.push(value);
        return;
    }
    match delta {
        // Never detach fields from the identity of an individual observation.
        Value::Object(fields) if !fields.iter().any(|(key, val)| entity_identity(key, val)) => {
            for (key, value) in fields {
                if *remaining == 0 || out.len() == MAX_FRAGMENTS {
                    break;
                }
                path.push(key);
                split_delta(value, path, remaining, out);
                path.pop();
            }
        }
        Value::Array(items) if items.len() <= 64 => {
            let Some(key) = items.first().and_then(entity_field) else {
                return;
            };
            let mut ids = HashSet::new();
            if !items.iter().all(|item| {
                item.get(key)
                    .is_some_and(|id| entity_identity(key, id) && ids.insert(id))
            }) {
                return;
            }
            // Greedily group whole keyed rows. Skip an oversized row rather
            // than letting it discard the other observations in this frame.
            let mut group = Vec::new();
            for item in items {
                group.push(item.clone());
                if fitting(Value::Array(group.clone()), path).is_none() {
                    group.pop();
                    if !group.is_empty() {
                        out.push(wrapped(Value::Array(std::mem::take(&mut group)), path));
                        if out.len() == MAX_FRAGMENTS {
                            return;
                        }
                    }
                    if fitting(Value::Array(vec![item.clone()]), path).is_some() {
                        group.push(item.clone());
                    }
                }
            }
            if !group.is_empty() {
                out.push(wrapped(Value::Array(group), path));
            }
        }
        _ => {}
    }
}

pub(super) fn record_passive_epistemic_delta(
    observations: &mut VecDeque<Value>,
    prev_ctx: &Value,
    curr_ctx: &Value,
    timeline: Option<&str>,
) -> usize {
    record(
        observations,
        prev_ctx,
        curr_ctx,
        timeline,
        Change::Discovery,
    )
}

pub(super) fn record_entity_refresh(
    observations: &mut VecDeque<Value>,
    prev_ctx: &Value,
    curr_ctx: &Value,
    timeline: Option<&str>,
) -> usize {
    record(observations, prev_ctx, curr_ctx, timeline, Change::Refresh)
}

fn record(
    observations: &mut VecDeque<Value>,
    prev_ctx: &Value,
    curr_ctx: &Value,
    timeline: Option<&str>,
    change: Change,
) -> usize {
    let previous_rev = prev_ctx["rev"].as_u64().unwrap_or(0);
    let rev = curr_ctx["rev"].as_u64().unwrap_or(0);
    if rev <= previous_rev {
        return 0;
    }
    let Some(delta) = extract(
        &prev_ctx["state_brief"],
        &curr_ctx["state_brief"],
        0,
        change,
    ) else {
        return 0;
    };
    let fragments = if delta.to_string().len() <= MAX_DELTA_BYTES {
        vec![delta]
    } else {
        let mut fragments = Vec::new();
        let mut remaining = MAX_FRAGMENT_NODES;
        split_delta(&delta, &mut Vec::new(), &mut remaining, &mut fragments);
        fragments
    };
    let count = fragments.len();
    let last_rev = observations.back().and_then(|last| last["rev"].as_u64());
    if count == 0
        || (observations.len() >= count
            && observations
                .iter()
                .skip(observations.len() - count)
                .zip(&fragments)
                .all(|(last, delta)| {
                    last["rev"].as_u64() == last_rev
                        && last["seen"] == *delta
                        && last["timeline"].as_str() == timeline
                }))
    {
        return 0;
    }
    for delta in fragments {
        let mut observation = json!({"rev": rev, "seen": delta});
        if change == Change::Refresh {
            observation["entity_refresh"] = json!(true);
        }
        if let Some(tag) = timeline {
            observation["timeline"] = json!(tag);
        }
        observations.push_back(observation);
        let window = if change == Change::Refresh {
            REFRESH_WINDOW
        } else {
            OBSERVATION_WINDOW
        };
        if observations.len() > window {
            observations.pop_front();
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extract_delta(previous: &Value, current: &Value, depth: usize) -> Option<Value> {
        extract(previous, current, depth, Change::Discovery)
    }

    #[test]
    fn memory_capture_distinguishes_new_entities_from_reorder_removal_and_ambiguity() {
        let a = json!({"item_id":"a", "label":"resident"});
        let b = json!({"item_id":"b", "label":"other"});
        let new = json!({"item_id":"c", "label":"newly seen"});
        let original = json!([a, b]);
        assert_eq!(extract_delta(&original, &json!([b, a]), 0), None);
        assert_eq!(extract_delta(&original, &json!([a]), 0), None);
        assert_eq!(extract_delta(&original, &json!([new, new]), 0), None);
        assert_eq!(extract_delta(&json!(["x"]), &json!(["x", "y"]), 0), None);
        assert_eq!(
            extract_delta(&original, &json!([a, new]), 0),
            Some(json!([new]))
        );
        assert_eq!(
            extract_delta(&original, &json!([new]), 0),
            Some(json!([new]))
        );
    }

    #[test]
    fn memory_capture_small_object_growth_records_only_real_evidence() {
        let frame = |rev, item| json!({"rev":rev, "state_brief":{"item":item}});
        let before = frame(1, json!({"item_id":"key-7","label":"Amber Key"}));
        let telemetry = frame(
            2,
            json!({
                "item_id":"key-7","label":"Amber Key","ui_status":"reconnecting",
                "last_feedback":"retrying","timestamp_ms":17
            }),
        );
        let mut buffer = VecDeque::new();
        assert_eq!(
            record_passive_epistemic_delta(&mut buffer, &before, &telemetry, Some("hall")),
            0
        );
        assert!(buffer.is_empty());

        let clue = frame(
            3,
            json!({
                "item_id":"key-7","label":"Amber Key","ui_status":"ready",
                "last_feedback":"done","timestamp_ms":18,"clue":"Opens the east door"
            }),
        );
        assert_eq!(
            record_passive_epistemic_delta(&mut buffer, &telemetry, &clue, Some("hall")),
            1
        );
        assert_eq!(
            buffer[0],
            json!({"rev":3,"timeline":"hall","seen":{
                "item":{"item_id":"key-7","label":"Amber Key","clue":"Opens the east door"}
            }})
        );
    }

    #[test]
    fn memory_capture_bounds_fragments_without_erasing_smaller_neighbors() {
        let frame = |rev, items: &[Value], marker: &str| json!({"rev":rev, "state_brief":{"reports":{"items":items, "marker":marker}}});
        let before = frame(1, &[], "before");
        let mut items = vec![json!({"id":"too-large","label":"火".repeat(200)})];
        items.extend((0..20).map(|id| json!({"id":id,"label":"水".repeat(120)})));
        let mut buffer = VecDeque::new();
        let burst = frame(2, &items, "after");
        assert_eq!(
            record_passive_epistemic_delta(&mut buffer, &before, &burst, Some("hall")),
            MAX_FRAGMENTS
        );
        assert!(buffer.iter().enumerate().all(|(id, obs)| {
            obs["timeline"] == "hall"
                && obs["rev"] == 2
                && obs["seen"].to_string().len() <= MAX_DELTA_BYTES
                && obs["seen"]["reports"]["items"][0]["id"] == id
        }));
        assert_eq!(
            record_passive_epistemic_delta(
                &mut buffer,
                &before,
                &frame(3, &items, "after"),
                Some("hall")
            ),
            0
        );
        let ambiguous = vec![items[0].clone(), items[1].clone(), items[1].clone()];
        assert_eq!(
            record_passive_epistemic_delta(
                &mut buffer,
                &before,
                &frame(4, &ambiguous, "after"),
                Some("hall")
            ),
            0
        );
    }
}
