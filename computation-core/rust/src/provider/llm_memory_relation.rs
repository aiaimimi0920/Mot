//! A bounded exact comparison between a public focus object and recalled objects.
use crate::provider::memory_observation::{entity_identity, entity_key};
use serde_json::{json, Map, Value};

const MAX_SOURCES: usize = 24;
const MAX_ROWS: usize = 4;
const MAX_BYTES: usize = 1024;
pub(super) const GUIDANCE: &str = "\n`current_to_history_matches` lists distinct earlier identifiers whose recorded fields equal a public focus object's fields now. Use these comparisons for a request about the other matching object; never return the focus identifier itself. Equality is only evidence about the listed fields, not another event.";

pub(super) fn focused_reply(command: &str, related: &[Value]) -> bool {
    let command: String = command
        .chars()
        .take(2048)
        .flat_map(char::to_lowercase)
        .collect();
    related.len() == 1
        && ["另一", "other", "another"]
            .iter()
            .any(|term| command.contains(term))
        && [
            "不要操作",
            "不要行动",
            "don't act",
            "no actions",
            "do not act",
        ]
        .iter()
        .any(|term| command.contains(term))
        && [
            "只答编号",
            "只答号码",
            "只回答编号",
            "only the number",
            "only its number",
            "just the number",
            "only the identifier",
        ]
        .iter()
        .any(|term| command.contains(term))
        && ![
            "分别",
            "依次",
            "同时",
            "以及",
            "并且",
            " and ",
            " also ",
            "respectively",
        ]
        .iter()
        .any(|term| command.contains(term))
}

pub(super) fn related(
    index: &[Value],
    current: &Value,
    timeline: Option<&str>,
    command: &str,
) -> Vec<Value> {
    let command: String = command
        .chars()
        .take(2048)
        .flat_map(char::to_lowercase)
        .collect();
    let words: Vec<_> = command
        .split(|c: char| !c.is_ascii_alphanumeric())
        .collect();
    let now = ["当前", "现在", "这张", "这个"]
        .iter()
        .any(|term| command.contains(term))
        || words
            .iter()
            .any(|word| matches!(*word, "current" | "currently" | "now"));
    let pair = ["配对", "匹配", "相同", "同样"]
        .iter()
        .any(|term| command.contains(term))
        || words.iter().any(|word| {
            matches!(
                *word,
                "same" | "pair" | "match" | "matches" | "matched" | "matching"
            )
        });
    if !now || !pair {
        return Vec::new();
    }
    let mut output = Vec::new();
    let mut bytes = MAX_BYTES - 1;
    let sources = current
        .as_object()
        .into_iter()
        .flatten()
        .take(MAX_SOURCES)
        .filter_map(|(part, data)| data.as_object().map(|data| (part, data)))
        .flat_map(|(part, data)| {
            data.iter()
                .map(move |(source, object)| (part, source, object))
        })
        .take(MAX_SOURCES)
        .filter_map(|(part, source, object)| {
            object.as_object().map(|fields| (part, source, fields))
        });
    for (part, source, fields) in sources {
        let Some((id_field, current_id)) = entity_key(fields) else {
            continue;
        };
        let scoped = index
            .iter()
            .filter(|row| row["part"] == part.as_str() && row["timeline"].as_str() == timeline)
            .filter_map(|row| row["entity"].as_object());
        for seen in scoped.clone() {
            let Some((seen_key, seen_id)) = entity_key(seen) else {
                continue;
            };
            if seen_key != id_field
                || seen_id == current_id
                || seen_id.is_string() != current_id.is_string()
            {
                continue;
            }
            let same: Map<_, _> = seen
                .iter()
                .filter(|(key, value)| {
                    !entity_identity(key, value)
                        && value
                            .as_str()
                            .is_some_and(|s| !s.is_empty() && s.len() <= 96)
                        && fields.get(*key) == Some(*value)
                })
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            if same.len() < 2 {
                continue;
            }
            let differs = |other: &Map<_, _>| {
                same.iter()
                    .any(|(key, value)| other.get(key).is_some_and(|candidate| candidate != value))
            };
            let mut discriminates = false;
            let mut conflict = false;
            for other in scoped.clone() {
                let Some((other_field, other_id)) = entity_key(other) else {
                    continue;
                };
                if other_field != id_field || other_id == current_id || !differs(other) {
                    continue;
                }
                if other_id == seen_id {
                    conflict = true;
                } else {
                    discriminates = true;
                }
            }
            if conflict || !discriminates {
                continue;
            }
            let hint = json!({
                "part":part, "current_source":source, "id_field":id_field,
                "current_id":current_id, "different_previously_observed_id":seen_id,
                "equal_observed_fields":same
            });
            if output.contains(&hint) {
                continue;
            }
            let size = hint.to_string().len() + 1;
            if output.len() == MAX_ROWS || size > bytes {
                return Vec::new(); // Do not turn a partial result into a unique match.
            }
            bytes -= size;
            output.push(hint);
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observed(timeline: &str, number: u64, label: &str, band: &str) -> Value {
        json!({"part":"test","timeline":timeline,"entity":{
            "sensor_number":number,"label":label,"band":band
        }})
    }

    #[test]
    fn relation_requires_two_shared_values_a_distinct_id_and_current_scope() {
        let current = json!({"test":{"active":{
            "sensor_number":8,"label":"north","band":"blue"
        }}});
        let mut history = vec![
            observed("today", 8, "north", "blue"),
            observed("today", 2, "north", "blue"),
            observed("prev", 3, "north", "blue"),
            observed("today", 4, "north", "green"),
        ];
        let command = "What other sensor matched the current one? Do not act, just the number.";
        let result = related(&history, &current, Some("today"), command);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0]["different_previously_observed_id"], 2);
        assert_eq!(
            result[0]["equal_observed_fields"],
            json!({"label":"north","band":"blue"})
        );
        assert!(focused_reply(command, &result));
        assert!(!focused_reply(
            "What other sensor matched the current one and when? Do not act, just the number.",
            &result
        ));
        assert!(!focused_reply(
            "Select the other sensor matching the current one, just the number.",
            &result
        ));
        history.push(observed("today", 2, "north", "red"));
        assert!(related(&history, &current, Some("today"), command).is_empty());
    }

    #[test]
    fn relation_keeps_multiple_eligible_ids_but_does_not_focus_to_one() {
        let current = json!({"test":{"active":{
            "sensor_number":8,"label":"north","band":"blue"
        }}});
        let history = [
            observed("today", 2, "north", "blue"),
            observed("today", 3, "north", "blue"),
            observed("today", 4, "south", "red"),
        ];
        let command = "What other sensor matches the current one? Do not act, only the identifier.";
        let result = related(&history, &current, Some("today"), command);
        assert_eq!(result.len(), 2);
        assert!(!focused_reply(command, &result));
    }
}
