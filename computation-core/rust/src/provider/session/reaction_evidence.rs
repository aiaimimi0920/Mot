use serde_json::{json, Value};

const MAX_BYTES: usize = 4096;
const MAX_NODES: usize = 256;
const MAX_CHANGES: usize = 12;

/// A short-lived, bounded sample of already projected facts, never a world model.
pub(super) struct ReactionBaseline {
    epoch: u64,
    rev: u64,
    leaves: Vec<(String, Value)>,
    grants: Option<super::reaction_grants::GrantSnapshot>,
}

impl ReactionBaseline {
    pub(super) fn capture(context: &Value) -> Option<Self> {
        let epoch = context["epoch"].as_u64().filter(|epoch| *epoch != 0)?;
        let rev = context["rev"].as_u64().filter(|rev| *rev != 0)?;
        let mut leaves = Vec::new();
        let mut nodes = MAX_NODES;
        let mut bytes = MAX_BYTES;
        collect(
            &context["state_brief"],
            "/state_brief",
            0,
            &mut nodes,
            &mut bytes,
            &mut leaves,
        );
        Some(Self {
            epoch,
            rev,
            leaves,
            grants: super::reaction_grants::snapshot(&context["active_methods"]),
        })
    }
}

// Arrays are deliberately not aligned by position: a moved entity is not a
// changed entity. Missing/null fields are not evidence of deletion or damage.
fn collect(
    value: &Value,
    path: &str,
    depth: usize,
    nodes: &mut usize,
    bytes: &mut usize,
    leaves: &mut Vec<(String, Value)>,
) {
    if *nodes == 0 {
        return;
    }
    *nodes -= 1;
    if depth > 6 || path.len() > 256 {
        return;
    }
    if let Some(fields) = value.as_object() {
        for (key, value) in fields {
            if *nodes == 0 || *bytes == 0 {
                break;
            }
            if key.len() > 128 {
                *nodes -= 1;
                continue;
            }
            let key = key.replace('~', "~0").replace('/', "~1");
            collect(
                value,
                &format!("{path}/{key}"),
                depth + 1,
                nodes,
                bytes,
                leaves,
            );
        }
    } else if scalar(value) {
        let size = serde_json::to_vec(&(path, value))
            .expect("JSON scalar")
            .len();
        if size <= *bytes {
            *bytes -= size;
            leaves.push((path.to_owned(), value.clone()));
        }
    }
}

fn scalar(value: &Value) -> bool {
    value.is_number() || value.is_boolean() || value.as_str().is_some_and(|s| s.len() <= 256)
}

// Resolve only object fields, even if a numeric key later becomes an array index.
// JSON Pointer alone would accidentally align an entity by its array position.
fn object_field<'a>(mut value: &'a Value, path: &str) -> Option<&'a Value> {
    for token in path.strip_prefix('/')?.split('/') {
        let key = token.replace("~1", "/").replace("~0", "~");
        value = value.as_object()?.get(&key)?;
    }
    Some(value)
}

pub(super) fn feedback(baseline: Option<ReactionBaseline>, current: &Value) -> String {
    let baseline = baseline.filter(|b| {
        current["epoch"].as_u64() == Some(b.epoch)
            && current["rev"].as_u64().is_some_and(|rev| rev > b.rev)
    });
    let mut changes = Vec::new();
    let mut remaining = MAX_BYTES;
    if let Some(baseline) = &baseline {
        for (path, before) in &baseline.leaves {
            let Some(after) = object_field(current, path) else {
                continue;
            };
            if before == after
                || !scalar(after)
                || std::mem::discriminant(before) != std::mem::discriminant(after)
            {
                continue;
            }
            let change = json!({"path": path, "before": before, "after": after});
            let size = change.to_string().len();
            if size > remaining {
                continue;
            }
            remaining -= size;
            changes.push(change);
            if changes.len() == MAX_CHANGES {
                break;
            }
        }
    }
    let grant_changes = super::reaction_grants::changes(
        baseline.as_ref().and_then(|b| b.grants.as_ref()),
        &current["active_methods"],
    );
    json!({"reaction_observation": {
        "epoch": current["epoch"], "from_rev": baseline.as_ref().map(|b| b.rev),
        "to_rev": current["rev"], "baseline_available": baseline.is_some(),
        "coverage": "partial scalar fields; not exhaustive; observed differences do not establish cause",
        "changes": changes,
        "grant_changes": grant_changes,
    }}).to_string()
}

#[cfg(test)]
#[path = "reaction_evidence_tests.rs"]
mod tests;
