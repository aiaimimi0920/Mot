//! Supplemental field history. Updates cannot displace primary observations
//! in ranking and are never forwarded to an external retrieval service.
use crate::provider::memory_mentions::IndependentMentions;
use crate::provider::memory_observation::{entity_key, entity_refresh};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};

const MAX_RECORDS: usize = 4;
const MAX_BYTES: usize = 2 * 1024;

pub(super) fn split(mut records: Vec<String>) -> (Vec<String>, Vec<Value>) {
    // Usually all records are primary. Keep their allocation and order even
    // when an ambiguous question falls back to ranking the whole history.
    let mut refresh = Vec::new();
    records.retain(|row| {
        if let Some(value) = entity_refresh(row) {
            refresh.push(value);
            false
        } else {
            true
        }
    });
    (records, refresh)
}

fn collect_ids<'a>(value: &'a Value, ids: &mut HashMap<&'a str, String>) {
    match value {
        Value::Object(object) => {
            if let Some(id) = entity_key(object).and_then(|(_, v)| v.as_str()) {
                if id.chars().nth(1).is_some() {
                    ids.entry(id).or_insert_with(|| id.to_lowercase());
                }
            }
            for child in object.values() {
                collect_ids(child, ids);
            }
        }
        Value::Array(items) => {
            for child in items {
                collect_ids(child, ids);
            }
        }
        _ => {}
    }
}

// Check coverage across the entire authorized window, not just siblings in
// one row. Multiple revisions of the same identifier share one lookup.
fn addressed_ids<'q>(rows: &[Value], query: &'q str) -> (HashSet<String>, IndependentMentions<'q>) {
    let mut ids = HashMap::new();
    for row in rows {
        collect_ids(&row["seen"], &mut ids);
    }
    let mentions = IndependentMentions::new(query, ids.values());
    let addressed = ids
        .into_iter()
        .filter(|(_, term)| mentions.first(term).is_some())
        .map(|(id, _)| id.to_owned())
        .collect();
    (addressed, mentions)
}

pub(super) fn select(newest_first: impl Iterator<Item = Value>, command: &str) -> Vec<String> {
    let rows: Vec<_> = newest_first.collect();
    if rows.is_empty() || command.is_empty() {
        return Vec::new();
    }
    let query: String = command
        .chars()
        .take(2048)
        .flat_map(char::to_lowercase)
        .collect();
    let (addressed, mentions) = addressed_ids(&rows, &query);
    if addressed.is_empty() {
        return Vec::new();
    }
    // "Pressure Valve" names an object; by itself it is not a request for
    // the pressure field. An update verb inside an ID is not a request either.
    let matches = |text: &str| mentions.first_outside_exact(&text.to_lowercase()).is_some();
    let asks_for_update = ["update", "updated", "changed", "更新", "变更"]
        .into_iter()
        .any(matches);
    let mut used = HashSet::new();
    let mut candidates = Vec::new();
    for mut row in rows {
        // A refresh is narrowly addressed, not a discovery of a new object
        // or a new event. Unmatched sibling updates stay out of the prompt.
        let mut selection = Selection {
            addressed: &addressed,
            matches: &matches,
            asks_for_update,
            timeline: row["timeline"].as_str(),
            groups: Vec::new(),
        };
        let Some(seen) = selection.filter(&row["seen"], &mut Vec::new()) else {
            continue;
        };
        let groups = selection.groups;
        row["seen"] = seen;
        let text = row.to_string();
        if text.len() + 2 <= MAX_BYTES && used.insert(text.clone()) {
            candidates.push((Some(text), groups));
        }
    }
    // Keep an older update to a different requested object before filling
    // the remaining slots with more revisions of an already represented one.
    let mut covered = HashSet::new();
    let mut remaining = MAX_BYTES - 1;
    let mut picked = Vec::new();
    for distinct in [true, false] {
        for (index, (text, groups)) in candidates.iter_mut().enumerate() {
            let Some(bytes) = text.as_ref().map(|text| text.len() + 1) else {
                continue;
            };
            if bytes > remaining || (distinct && groups.iter().all(|id| covered.contains(id))) {
                continue;
            }
            covered.extend(groups.iter().cloned());
            remaining -= bytes;
            picked.push((index, text.take().unwrap()));
            if picked.len() == MAX_RECORDS {
                break;
            }
        }
        if picked.len() == MAX_RECORDS {
            break;
        }
    }
    picked.sort_unstable_by_key(|(index, _)| std::cmp::Reverse(*index));
    picked.into_iter().map(|(_, text)| text).collect()
}

struct Selection<'a, F> {
    addressed: &'a HashSet<String>,
    matches: &'a F,
    asks_for_update: bool,
    timeline: Option<&'a str>,
    groups: Vec<String>,
}

impl<F: Fn(&str) -> bool> Selection<'_, F> {
    fn filter<'a>(&mut self, value: &'a Value, path: &mut Vec<Option<&'a str>>) -> Option<Value> {
        match value {
            Value::Object(object) => {
                let mut selected = Map::new();
                for (key, value) in object {
                    path.push(Some(key));
                    if let Some(child) = self.filter(value, path) {
                        selected.insert(key.clone(), child);
                    }
                    path.pop();
                }
                if let Some((id_field, id_value)) = entity_key(object) {
                    if id_value
                        .as_str()
                        .is_some_and(|id| self.addressed.contains(id))
                    {
                        let updates = object.iter().filter(|(k, v)| {
                            k.as_str() != id_field
                                && (v.is_boolean() || v.is_number() || v.is_string())
                        });
                        let all = self.asks_for_update
                            && !updates.clone().any(|(key, _)| (self.matches)(key));
                        for (key, value) in updates.filter(|(key, _)| all || (self.matches)(key)) {
                            selected.insert(key.clone(), value.clone());
                            self.groups.push(
                                json!([self.timeline, path, id_field, id_value, key]).to_string(),
                            );
                        }
                    }
                    if !selected.is_empty() {
                        selected.insert(id_field.clone(), id_value.clone());
                    }
                }
                (!selected.is_empty()).then_some(Value::Object(selected))
            }
            Value::Array(values) => {
                path.push(None);
                let selected: Vec<_> = values.iter().filter_map(|v| self.filter(v, path)).collect();
                path.pop();
                (!selected.is_empty()).then_some(Value::Array(selected))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn refreshes_select_only_addressed_fields_and_keep_their_collection() {
        let row = json!({
            "entity_refresh":true, "rev":7, "timeline":"deck",
            "seen":{"hold":[
                {"id":"crown","gold":100,"walk_cost":6},
                {"id":"silver","gold":20}
            ]}
        });
        for command in [
            "crown was put in my backpack",
            "crowns gold",
            "gold",
            "crown price",
        ] {
            assert!(select([row.clone()].into_iter(), command).is_empty());
        }
        let selected = select([row.clone(), row].into_iter(), "updated `gold` for CROWN?");
        assert_eq!(selected.len(), 1);
        assert_eq!(
            serde_json::from_str::<Value>(&selected[0]).unwrap(),
            json!({
                "entity_refresh":true,"rev":7,"timeline":"deck",
                "seen":{"hold":[{"id":"crown","gold":100}]}
            })
        );
    }

    #[test]
    fn refreshes_match_full_identifiers_across_rows_and_allow_a_second_mention() {
        let row = |id, rev| json!({"entity_refresh":true,"rev":rev,"seen":{"items":[{"id":id,"pressure":rev}]}});
        let records = [
            row("压力阀", 4),
            row("北侧压力阀", 3),
            row("Valve A", 2),
            row("East Valve A", 1),
        ];
        let selected = |command| select(records.clone().into_iter(), command);
        assert_eq!(selected("北侧压力阀的 pressure"), [records[1].to_string()]);
        assert_eq!(
            selected("北侧压力阀和压力阀的 pressure"),
            [records[1].to_string(), records[0].to_string()]
        );
        assert_eq!(selected("EAST valve A pressure"), [records[3].to_string()]);
        assert_eq!(
            selected("East Valve A and Valve A pressure"),
            [records[3].to_string(), records[2].to_string()]
        );
        assert!(selected("East Valve A2 pressure").is_empty());
    }

    #[test]
    fn identifier_words_do_not_double_as_field_or_update_requests() {
        for (id, field) in [
            ("Pressure Valve", "pressure"),
            ("北侧压力阀", "压力"),
            ("更新台", "读数"),
        ] {
            let row = json!({"entity_refresh":true,"rev":8,"seen":{"gauge":{"id":id,(field):17}}});
            assert!(select([row.clone()].into_iter(), id).is_empty(), "{id}");
            assert_eq!(
                select([row.clone()].into_iter(), &format!("{id} {field}")),
                [row.to_string()]
            );
        }
    }

    #[test]
    fn refresh_requests_cannot_straddle_an_identifier() {
        for (id, query, metric) in [
            ("日更", "日更新了什么？", "读数"),
            ("新风机", "更新风机吗？", "读数"),
            ("液压", "液压力如何？", "压力"),
            ("力矩表", "压力矩表如何？", "压力"),
        ] {
            let row = json!({"entity_refresh":true,"rev":8,"seen":{"gauge":{"id":id,(metric):17}}});
            assert!(
                select([row.clone()].into_iter(), query).is_empty(),
                "{query}"
            );
            assert_eq!(
                select(
                    [row.clone()].into_iter(),
                    &format!("{query} 再说说{metric}")
                ),
                [row.to_string()]
            );
        }
    }

    #[test]
    fn refreshes_preserve_parent_identity_without_matching_a_label_or_ambiguous_key() {
        let row = json!({"entity_refresh":true,"rev":8,"seen":{"rack":{"rack_id":"outer","children":[
            {"item_id":"East Valve A","pressure":6,"other":9},
            {"id":"Valve A","pressure":7},
            {"name":"East Valve A","pressure":8},
            {"item_id":"East Valve A","valve_id":"secondary","pressure":10}
        ]}}});
        let got = select([row].into_iter(), "East Valve A pressure");
        assert_eq!(
            got,
            [
                json!({"entity_refresh":true,"rev":8,"seen":{"rack":{"rack_id":"outer","children":[
                    {"item_id":"East Valve A","pressure":6}
                ]}}})
                .to_string()
            ]
        );
    }

    #[test]
    fn refreshes_keep_only_the_latest_four_addressed_revisions() {
        let newest_first = (1..=12).rev().map(|rev| {
            json!({"entity_refresh":true,"rev":rev,"seen":{"items":[{"id":"压力阀","level":rev}]}})
        });
        let selected = select(newest_first, "压力阀上次更新后的读数");
        let revisions: Vec<_> = selected
            .iter()
            .map(|record| {
                serde_json::from_str::<Value>(record).unwrap()["rev"]
                    .as_u64()
                    .unwrap()
            })
            .collect();
        assert_eq!(revisions, [9, 10, 11, 12]);
    }
}
