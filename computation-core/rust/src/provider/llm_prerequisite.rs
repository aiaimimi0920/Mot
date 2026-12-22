//! Resolve only an unambiguous prerequisite for a staged first target.
//! An unrelated ready action is not evidence that it unlocks this target.
use super::{json, validate_step_schema, PlannedStep, Value};

enum Hint<'a> {
    Unique,
    Id(&'a str, Option<&'a str>),
    Name(&'a str),
}

fn parse_hint(hint: &str) -> Option<Hint<'_>> {
    // Only recognize a positive reference, not a mention inside arbitrary
    // prose, a resource ID or a list of alternatives.
    let method = match hint {
        "" | "requires_proximity" | "move_within_range" | "Move closer" | "Move closer first" => {
            return Some(Hint::Unique)
        }
        h if h.starts_with("requires_") => h.strip_prefix("requires_method:")?.trim(),
        h if h.starts_with("Call ") => h.strip_prefix("Call ")?.strip_suffix(" first")?.trim(),
        h if h.starts_with("先用") => {
            let (id, tail) = h.strip_prefix("先用")?.split_once('再')?;
            if tail.contains('#') {
                return None;
            }
            id.trim()
        }
        h => h,
    };
    let (id, name) = if let Some((name, rest)) = method.split_once(" (#") {
        (rest.strip_suffix(')')?, Some(name))
    } else if let Some(id) = method.strip_prefix('#') {
        (id, None)
    } else {
        return (!method.is_empty() && !method.contains('#')).then_some(Hint::Name(method));
    };
    if id.is_empty()
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return None;
    }
    Some(Hint::Id(id, name))
}

pub(super) fn resolve(
    staged_method: &str,
    actor: &str,
    staged_grant: &Value,
    target_id: Option<&str>,
    grants: &[Value],
    capabilities: &[Value],
    permitted: &Value,
) -> Option<PlannedStep> {
    let tid = target_id?;
    let target = staged_grant["targets"]
        .as_array()?
        .iter()
        .find(|t| t["target_id"] == tid)?;
    if target["readiness"] != "staged" {
        return None;
    }
    let hint = match &target["prerequisite_hint"] {
        Value::Null => "",
        Value::String(s) => s.trim(),
        _ => return None,
    };
    let hint = parse_hint(hint)?;
    let args = json!({"target_id":tid});
    let mut selected = None;
    for grant in grants {
        let Some(mid) = grant["method_id"].as_str() else {
            continue;
        };
        if mid == staged_method
            || grant["actor"] != actor
            || !permitted[mid]
                .as_array()
                .is_some_and(|actors| actors.iter().any(|a| a == actor))
            || !grant["targets"].as_array().is_some_and(|ts| {
                ts.iter()
                    .any(|t| t["target_id"] == tid && t["readiness"] == "ready")
            })
        {
            continue;
        }
        let Some(cap) = capabilities.iter().find(|c| c["method_id"] == mid) else {
            continue;
        };
        let matches = match hint {
            Hint::Id(id, name) => {
                mid.strip_prefix('#') == Some(id) && name.is_none_or(|s| cap["name"] == s)
            }
            Hint::Unique => grant["readiness"] == "ready",
            Hint::Name(name) => cap["name"] == name,
        };
        if !matches || validate_step_schema(&args, &cap["params_schema"]).is_err() {
            continue;
        }
        if selected.is_some() {
            return None;
        }
        selected = Some(mid);
    }
    Some(PlannedStep {
        method_id: selected?.to_owned(),
        actor: actor.to_owned(),
        args,
    })
}
