//! Supplemental field history. Updates cannot displace primary observations
//! in ranking and are never forwarded to an external retrieval service.
use crate::provider::memory_observation::{entity_identity, entity_refresh};
use serde_json::{json, Map, Value};
use std::collections::HashSet;

const MAX_RECORDS: usize = 4;
const MAX_BYTES: usize = 2 * 1024;

pub(super) fn split(records: Vec<String>) -> (Vec<String>, Vec<Value>) {
    let mut primary = Vec::new();
    let mut refresh = Vec::new();
    for row in records {
        match entity_refresh(&row) {
            Some(value) => refresh.push(value),
            None => primary.push(row),
        }
    }
    (primary, refresh)
}

pub(super) fn select(newest_first: impl Iterator<Item = Value>, command: &str) -> Vec<String> {
    let query: String = command
        .chars()
        .take(2048)
        .flat_map(char::to_lowercase)
        .collect();
    let exact_words: HashSet<_> = query
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .collect();
    let matches = |text: &str| {
        let value = text.to_lowercase();
        if value.is_ascii() {
            exact_words.contains(value.as_str())
        } else {
            query.contains(&value)
        }
    };
    let asks_for_update = ["update", "updated", "changed", "更新", "变更"]
        .into_iter()
        .any(matches);
    let mut used = HashSet::new();
    let mut candidates = Vec::new();
    for mut row in newest_first {
        // A refresh is narrowly addressed, not a discovery of a new object
        // or a new event. Unmatched sibling updates stay out of the prompt.
        let mut selection = Selection {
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
    matches: &'a F,
    asks_for_update: bool,
    timeline: Option<&'a str>,
    groups: Vec<String>,
}

impl<F: Fn(&str) -> bool> Selection<'_, F> {
    fn filter<'a>(&mut self, value: &'a Value, path: &mut Vec<Option<&'a str>>) -> Option<Value> {
        match value {
            Value::Object(object) => {
                let mut ids = object.iter().filter(|(k, v)| entity_identity(k, v));
                let id = object
                    .get_key_value("id")
                    .filter(|(k, v)| entity_identity(k, v))
                    .or_else(|| {
                        let first = ids.next()?;
                        ids.next().is_none().then_some(first)
                    });
                let mut selected = Map::new();
                for (key, value) in object {
                    path.push(Some(key));
                    if let Some(child) = self.filter(value, path) {
                        selected.insert(key.clone(), child);
                    }
                    path.pop();
                }
                if let Some((id_field, id_value)) = id {
                    if id_value
                        .as_str()
                        .filter(|s| s.chars().count() >= 2)
                        .is_some_and(self.matches)
                    {
                        let updates = object.iter().filter(|(k, v)| {
                            k.as_str() != id_field
                                && (v.is_boolean() || v.is_number() || v.is_string())
                        });
                        let exact = updates.clone().any(|(key, _)| (self.matches)(key));
                        for (key, value) in updates.filter(|(key, _)| {
                            (self.matches)(key) || (self.asks_for_update && !exact)
                        }) {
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
