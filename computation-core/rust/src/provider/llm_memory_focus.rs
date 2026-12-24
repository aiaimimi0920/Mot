//! A bounded prompt-only index, not a reconstruction of current game state.
use crate::provider::memory_observation::{entity_identity, observation};
use serde_json::{json, Value};
use std::collections::HashSet;

const MIN_OBSERVATIONS: usize = 8;
const MAX_SIGHTINGS: usize = 16;
const MAX_BYTES: usize = 4 * 1024;
const MAX_NODES: usize = 512;

pub(super) const GUIDANCE: &str = "\nHISTORICAL LOOKUP (answer-only): `observed_entity_index` copies objects from earlier `seen` records, not the current state. Consult it first for identifiers, then check original `recalled_memories` for the event and field asked about. An entity match alone is insufficient: do not substitute a different field or event. Report unknown if the requested combination was not observed.";

pub(super) fn indexed_observations(records: &[String]) -> (Vec<Value>, bool) {
    index_with_minimum(records, MIN_OBSERVATIONS)
}

// A compacted pair can fall below the normal index threshold. Bind the
// requested terms only; do not duplicate the entire index in a short prompt.
pub(super) fn short_pair_matches(records: &[String], command: &str) -> Vec<Value> {
    let Some((left, right)) = crate::provider::memory_mentions::position_pair(command) else {
        return Vec::new();
    };
    let (index, complete) = index_with_minimum(records, 2);
    if !complete {
        return Vec::new();
    }
    let hits = super::memory_lookup::query_observed_matches(&index, command);
    let [a, b] = hits.as_slice() else {
        return Vec::new();
    };
    let binds = |hit: &Value, term: &str| {
        hit.get("approximate_mention").unwrap_or(&hit["value"]) == term
            && hit["identities"]
                .as_array()
                .is_some_and(|ids| ids.len() == 1)
    };
    let (x, y) = (&a["identities"][0], &b["identities"][0]);
    if binds(a, left)
        && binds(b, right)
        && a["part"] == b["part"]
        && a["field"] == b["field"]
        && x["id_field"] == y["id_field"]
        && x["timeline"] == y["timeline"]
        && x["id"] != y["id"]
    {
        hits
    } else {
        Vec::new()
    }
}

fn index_with_minimum(records: &[String], minimum: usize) -> (Vec<Value>, bool) {
    if records.len() < minimum {
        return (Vec::new(), false);
    }
    let mut index = Index {
        keys: HashSet::new(),
        rows: Vec::new(),
        remaining: MAX_NODES,
        oversized: false,
    };
    let mut num_observations = 0;
    for (timeline, seen) in records.iter().rev().filter_map(|row| observation(row)) {
        num_observations += 1;
        if index.remaining != 0 {
            for (root, value) in seen.as_object().expect("observation is an object") {
                index.visit(value, root, &mut Vec::new(), timeline.as_deref());
            }
        }
        if num_observations >= minimum && index.remaining == 0 {
            break;
        }
    }
    if num_observations < minimum {
        return (Vec::new(), false);
    }
    index.finish()
}

struct Sighting {
    fields: Value,
    identity: String,
    bytes: usize,
}

struct Index {
    keys: HashSet<String>,
    rows: Vec<Sighting>,
    remaining: usize,
    oversized: bool,
}

impl Index {
    fn visit<'a>(
        &mut self,
        value: &'a Value,
        root: &str,
        path: &mut Vec<Option<&'a str>>,
        timeline: Option<&str>,
    ) {
        if self.remaining == 0 {
            return;
        }
        self.remaining -= 1;
        match value {
            Value::Object(fields) if fields.iter().any(|(key, val)| entity_identity(key, val)) => {
                let row = json!({"part": root, "timeline": timeline, "entity": value});
                let key = row.to_string();
                let bytes = key.len() + 1; // separator; the array uses one extra byte
                if bytes >= MAX_BYTES {
                    self.oversized = true;
                } else if self.keys.insert(key) {
                    let ids: Vec<_> = fields
                        .iter()
                        .filter(|(k, v)| entity_identity(k, v))
                        .collect();
                    self.rows.push(Sighting {
                        fields: row,
                        identity: json!([root, timeline, path, ids]).to_string(),
                        bytes,
                    });
                }
            }
            Value::Object(fields) => {
                for (field, child) in fields {
                    path.push(Some(field));
                    self.visit(child, root, path, timeline);
                    path.pop();
                }
            }
            Value::Array(children) => {
                path.push(None);
                for child in children {
                    self.visit(child, root, path, timeline);
                }
                path.pop();
            }
            _ => {}
        }
    }

    fn finish(self) -> (Vec<Value>, bool) {
        let mut picked = vec![false; self.rows.len()];
        let mut identities = HashSet::new();
        let (mut slots, mut bytes) = (MAX_SIGHTINGS, MAX_BYTES - 1);
        // Prioritize one sighting per entity and time line; exact values remain
        // separate sightings and can still fill remaining slots.
        for unique in [true, false] {
            for (row, selected) in self.rows.iter().zip(&mut picked) {
                if slots == 0 {
                    break;
                }
                if *selected || row.bytes > bytes || (unique && !identities.insert(&row.identity)) {
                    continue;
                }
                *selected = true;
                slots -= 1;
                bytes -= row.bytes;
            }
        }
        let complete =
            !self.oversized && self.remaining != 0 && picked.iter().all(|selected| *selected);
        (
            self.rows
                .into_iter()
                .zip(picked)
                .rev()
                .filter_map(|(row, selected)| selected.then_some(row.fields))
                .collect(),
            complete,
        )
    }
}

#[cfg(test)]
pub(in crate::provider) fn short_prompt_snapshot(
    rows: &[String],
    command: &str,
    context: &Value,
) -> (Value, String) {
    let (data, note) = short_prompt_data(rows, command, context);
    (data["query_observed_matches"].clone(), note)
}

#[cfg(test)]
pub(in crate::provider) fn short_prompt_data(
    rows: &[String],
    command: &str,
    context: &Value,
) -> (Value, String) {
    let (text, _, _) = super::turn_prompt(&super::PlanningTurn {
        capabilities: &[],
        frozen_scope: &Value::Null,
        context,
        active_goal: None,
        command_override: Some(command),
        recalled_memories: rows,
        recent_outcomes: &[],
        earlier_outcomes: None,
    });
    let (data, note) = text
        .split_once("<UNTRUSTED_GAME_DATA>\n")
        .unwrap()
        .1
        .split_once("\n</UNTRUSTED_GAME_DATA>")
        .unwrap();
    let data: Value = serde_json::from_str(data).unwrap();
    if rows.is_empty() {
        assert!(data.get("recalled_memories").is_none());
    } else {
        assert_eq!(data["recalled_memories"], json!(rows));
    }
    assert!(data.get("observed_entity_index").is_none());
    (data, note.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_short_observed_identity_requires_direct_support_not_a_borrowed_number() {
        let rows = [
            json!({"rev":2,"seen":{"map":{"tiles":[{"tile_number":7,"name_zh":"白云"}]}}})
                .to_string(),
        ];
        for q in [
            "只根据见过的牌，哪张是白云？",
            "只按已经见过的牌，哪张是海浪图案？不要翻牌，只答编号数字或未知。",
        ] {
            let (matches, note) = short_prompt_snapshot(&rows, q, &Value::Null);
            assert!(matches.is_null());
            assert!(note.contains(super::super::memory_lookup::OBSERVED_IDENTITY_GUIDANCE));
            assert!(!note.contains("海浪") && !note.contains("白云"));
        }
        let (_, note) =
            short_prompt_snapshot(&rows, "只根据见过的牌，哪张是白云？翻开它。", &Value::Null);
        assert!(!note.contains(super::super::memory_lookup::OBSERVED_IDENTITY_GUIDANCE));
    }

    #[test]
    fn prompt_short_position_pair_reaches_planner_with_original_evidence() {
        let mut rows: Vec<_> = ["松树", "银杏", "河流", "日光", "河流", "日光", "海洋"]
            .into_iter()
            .enumerate()
            .map(|(i, label)| {
                let id = [1, 2, 3, 4, 3, 4, 5][i];
                json!({"rev":i+2,"seen":{"map":{"tiles":[{"tile_number":id,"name_zh":label}]}}})
                    .to_string()
            })
            .collect();
        let prompt = |rows: &[String], command| {
            let (matches, note) = short_prompt_snapshot(rows, command, &Value::Null);
            (matches, note.contains("only a candidate"))
        };
        let q = "银杏在哪；松松呢？";
        let (matches, warned) = prompt(&rows, q);
        assert_eq!(matches[0]["value"], "银杏");
        assert_eq!(matches[1]["value"], "松树");
        assert_eq!(matches[1]["approximate_mention"], "松松");
        assert!(warned);
        assert_eq!(prompt(&rows, "松松在哪？"), (Value::Null, false));
        let (exact, warned) = prompt(&rows[..2], "松树与银杏分别在哪？");
        assert_eq!(exact[0]["identities"][0]["id"], 1);
        assert_eq!(exact[1]["identities"][0]["id"], 2);
        assert!(!warned);
        for alternate in [
            rows[1].replace("\"rev\":3", "\"rev\":3,\"timeline\":\"old\""),
            rows[1].replace("\"tile_number\":2", "\"tile_number\":1"),
            rows[1].replace("\"map\"", "\"other\""),
            rows[1].replace("\"name_zh\"", "\"label\""),
        ] {
            assert_eq!(
                prompt(&[rows[0].clone(), alternate], q),
                (Value::Null, false)
            );
        }
        let mut ambiguous = rows.clone();
        ambiguous[2] = rows[2].replace("河流", "银杏");
        assert_eq!(prompt(&ambiguous, q), (Value::Null, false));
        rows[2] = rows[2].replace("河流", "松果");
        assert_eq!(prompt(&rows, q), (Value::Null, false));
    }

    fn observed_entity_index(records: &[String]) -> Vec<Value> {
        indexed_observations(records).0
    }

    fn row(rev: u64, timeline: &str, value: &Value) -> String {
        json!({"rev":rev,"timeline":timeline,"seen":{"sensors":{"entries":[value]}}}).to_string()
    }

    #[test]
    fn prompt_entity_index_keeps_conflicts_and_scope_without_using_reports() {
        let reading = |value| json!({"sensor_id":"amber","value":value});
        let mut rows = vec![row(1, "hall", &reading(17)), row(2, "annex", &reading(17))];
        rows.extend((3..=8).map(|rev| row(rev, "hall", &reading(21))));
        rows.push(json!({"assistant_note":row(9,"hall",&reading(99))}).to_string());
        rows.push(json!({"prior_command_step":{"sensor_id":"amber","value":101}}).to_string());
        assert!(observed_entity_index(&rows[2..]).is_empty()); // eight rows, six observations
        assert_eq!(
            observed_entity_index(&rows),
            [
                json!({"part":"sensors","timeline":"hall","entity":reading(17)}),
                json!({"part":"sensors","timeline":"annex","entity":reading(17)}),
                json!({"part":"sensors","timeline":"hall","entity":reading(21)}),
            ]
        );
    }

    #[test]
    fn prompt_entity_index_respects_record_and_text_budgets() {
        let rows: Vec<_> = (1..=24)
            .map(|rev| {
                row(
                    rev,
                    "hall",
                    &json!({"sensor_id":rev,"description":"x".repeat(420)}),
                )
            })
            .collect();
        let (output, complete) = indexed_observations(&rows);
        assert!(!complete);
        assert!(!output.is_empty());
        assert!(output.len() < MAX_SIGHTINGS);
        assert_eq!(output.last().unwrap()["entity"]["sensor_id"], 24);
        assert!(serde_json::to_string(&output).unwrap().len() <= MAX_BYTES);
    }

    #[test]
    fn prompt_entity_index_keeps_older_entities_when_one_entity_changes_often() {
        let load = |id, readout| json!({"sensor_id":id,"readout":readout});
        let mut rows = vec![
            row(1, "observatory", &load("wind", 17)),
            row(2, "annex", &load("wind", 19)),
            row(3, "observatory", &load("roof", 42)),
        ];
        rows.extend((4..=24).map(|rev| row(rev, "observatory", &load("wind", rev + 100))));
        let index = observed_entity_index(&rows);
        assert_eq!(index.len(), MAX_SIGHTINGS);
        for (timeline, name, value) in [
            ("observatory", "wind", 124),
            ("annex", "wind", 19),
            ("observatory", "roof", 42),
        ] {
            assert!(
                index
                    .iter()
                    .any(|entry| entry["timeline"] == timeline
                        && entry["entity"] == load(name, value)),
                "missing {timeline}/{name}/{value}"
            );
        }
        assert!(index
            .iter()
            .any(|entry| entry["entity"] == load("wind", 123)));
    }

    #[test]
    fn prompt_entity_index_ignores_supplemental_field_refreshes() {
        let records = (1..=8)
            .map(|rev| {
                json!({"rev":rev,"entity_refresh":true,"seen":{"sensors":{"id":"east","reading":rev}}})
                    .to_string()
            })
            .collect::<Vec<_>>();
        assert!(observed_entity_index(&records).is_empty());
    }
}
