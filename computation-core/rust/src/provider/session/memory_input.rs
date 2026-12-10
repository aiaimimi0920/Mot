//! Retrieval input is evidence, not an instruction or an inferred world model.
use serde_json::Value;

const MAX_NODES: usize = 128;
const MAX_CHARS: usize = 1024;

#[cfg(test)]
#[path = "memory_input_flow_tests.rs"]
mod flow_tests;

pub(super) fn state_query(context: &Value) -> String {
    let mut out = String::new();
    let mut nodes = MAX_NODES;
    let mut chars = MAX_CHARS;
    collect(&context["state_brief"], 0, &mut nodes, &mut chars, &mut out);
    out
}

fn append(text: &str, chars: &mut usize, out: &mut String) {
    if *chars == 0 {
        return;
    }
    // Bound individual fields so one verbose description cannot consume all
    // available context. Whitespace prevents tokens joining across fields.
    for c in text.chars().take(128).take(chars.saturating_sub(1)) {
        out.push(c);
        *chars -= 1;
    }
    out.push(' ');
    *chars -= 1;
}

fn collect(value: &Value, depth: usize, nodes: &mut usize, chars: &mut usize, out: &mut String) {
    if *nodes == 0 || *chars == 0 {
        return;
    }
    *nodes -= 1;
    if depth > 5 {
        return;
    }
    match value {
        Value::String(text) => append(text, chars, out),
        Value::Array(values) => {
            for value in values {
                if *nodes == 0 || *chars == 0 {
                    break;
                }
                collect(value, depth + 1, nodes, chars, out);
            }
        }
        Value::Object(fields) => {
            // A large projected list (board, inventory, nearby entities) may
            // use the entire walk budget. First read bounded sibling fields
            // such as an active or selected object, then expand the lists.
            let bounded = fields.iter().take(*nodes);
            for (key, value) in bounded
                .clone()
                .filter(|(_, value)| !value.is_array())
                .chain(bounded.filter(|(_, value)| value.is_array()))
            {
                if *nodes == 0 || *chars == 0 {
                    break;
                }
                // Do not revive the names of fields whose values are hidden.
                if !value.is_null() && !value.is_object() && !value.is_array() {
                    append(key, chars, out);
                }
                collect(value, depth + 1, nodes, chars, out);
            }
        }
        // Bare numbers/booleans are poor lexical anchors. Field names above
        // preserve the topic without inferring danger, causality or intent.
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn memory_query_uses_only_current_visible_state() {
        let query = state_query(&json!({
            "state_brief": {"item":"蓝色钥匙", "hp":25, "secret_location":null},
            "reply_text":"invented ruby", "player_command":"other command",
            "matched_cold_slices":{"private":"hidden treasure"}
        }));
        assert!(query.contains("蓝色钥匙"));
        assert!(query.contains("hp"));
        for excluded in [
            "secret_location",
            "invented",
            "other command",
            "hidden treasure",
        ] {
            assert!(!query.contains(excluded));
        }
        assert!(state_query(&json!({"state_brief":null})).is_empty());
    }

    #[test]
    fn memory_query_work_and_text_are_bounded() {
        let state = json!({"state_brief":vec!["长文本".repeat(1000); 1000]});
        assert!(state_query(&state).chars().count() <= MAX_CHARS);
        let mut nodes = 2;
        let mut chars = MAX_CHARS;
        let mut out = String::new();
        collect(
            &json!([null, null, "must not read"]),
            0,
            &mut nodes,
            &mut chars,
            &mut out,
        );
        assert_eq!(nodes, 0);
        assert!(out.is_empty());
    }
}
