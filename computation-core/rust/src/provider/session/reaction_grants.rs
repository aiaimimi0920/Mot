use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(super) type GrantSnapshot = BTreeMap<(String, String), String>;

pub(super) fn same_grants(a: &Value, b: &Value) -> bool {
    if a == b {
        return true;
    }
    let (Some(a), Some(b)) = (a.as_array(), b.as_array()) else {
        return false;
    };
    if a.len() != b.len() {
        return false;
    }
    let sorted = |items: &[Value]| {
        let mut items: Vec<String> = items.iter().map(Value::to_string).collect();
        items.sort_unstable();
        items
    };
    sorted(a) == sorted(b)
}

// Match by method and actor, never list position. Unknown/duplicate identities
// or oversized samples cannot establish a readiness transition.
pub(super) fn snapshot(value: &Value) -> Option<GrantSnapshot> {
    let grants = value.as_array().filter(|v| v.len() <= 64)?;
    let mut result = BTreeMap::new();
    let mut bytes = 0;
    for grant in grants {
        let method = grant["method_id"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 128)?;
        let actor = grant["actor"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 64)?;
        let readiness = grant["readiness"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 64)?;
        bytes += method.len() + actor.len() + readiness.len();
        if bytes > 2048
            || result
                .insert((method.into(), actor.into()), readiness.into())
                .is_some()
        {
            return None;
        }
    }
    Some(result)
}

pub(super) fn changes(before: Option<&GrantSnapshot>, current: &Value) -> Vec<Value> {
    let (Some(before), Some(after)) = (before, snapshot(current)) else {
        return Vec::new();
    };
    before
        .iter()
        .filter_map(|((method, actor), readiness)| {
            let next = after.get(&(method.clone(), actor.clone()))?;
            (readiness != next).then(|| {
                json!({
                    "method_id": method, "actor": actor, "before": readiness, "after": next
                })
            })
        })
        .take(8)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reaction_grant_order_is_not_a_meaningful_change() {
        let a = json!({"method_id": "#01", "actor": "companion", "readiness": "ready"});
        let b = json!({"method_id": "#02", "actor": "companion", "readiness": "staged"});
        assert!(same_grants(&json!([a, b]), &json!([b, a])));
        assert!(!same_grants(&json!([a, b]), &json!([a, a])));
        let mut changed = b.clone();
        changed["readiness"] = json!("ready");
        assert!(!same_grants(&json!([a, b]), &json!([a, changed])));
    }

    #[test]
    fn reaction_grant_changes_bind_actor_identity_and_skip_ambiguous_samples() {
        let a = json!({"method_id": "#01", "actor": "companion", "readiness": "staged"});
        let mut ready = a.clone();
        ready["readiness"] = json!("ready");
        let before = snapshot(&json!([a])).unwrap();
        assert_eq!(
            changes(Some(&before), &json!([ready])),
            json!([{
                "method_id": "#01", "actor": "companion", "before": "staged", "after": "ready"
            }])
            .as_array()
            .unwrap()
            .clone()
        );
        ready["actor"] = json!("player");
        assert!(changes(Some(&before), &json!([ready])).is_empty());
        assert!(snapshot(&json!([a, a])).is_none());
        assert!(snapshot(&json!(vec![a; 65])).is_none());
    }
}
