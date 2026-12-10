//! Bounded retrieval priority for a literal name on a directly observed entity.
use crate::provider::memory_observation::entity_key;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashSet};

const MAX_NAMES_PER_RECORD: usize = 16;
const MAX_AMBIGUITY: usize = 2;
const MAX_ANCHORS: usize = 4;

pub(super) struct Name {
    identity: String,
    text: String,
}

pub(super) fn collect(fields: &Map<String, Value>, path: &[String], out: &mut Vec<Name>) {
    let Some((id_field, id)) = entity_key(fields) else {
        return;
    };
    for text in [fields.get("name"), fields.get("label"), Some(id)]
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|text| text.len() <= 96 && text.trim().chars().count() >= 2)
    {
        if out.len() == MAX_NAMES_PER_RECORD {
            return;
        }
        out.push(Name {
            identity: json!([path, id_field, id]).to_string(),
            text: text.trim().to_lowercase(),
        });
    }
}

fn mentions<'a>(query: &'a str, name: &'a str) -> impl Iterator<Item = usize> + 'a {
    let same_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    query.match_indices(name).filter_map(move |(start, hit)| {
        let end = start + hit.len();
        let boundary = |neighbor: Option<char>, edge: Option<char>| {
            !edge.is_some_and(same_word) || !neighbor.is_some_and(same_word)
        };
        (boundary(query[..start].chars().next_back(), hit.chars().next())
            && boundary(query[end..].chars().next(), hit.chars().next_back()))
        .then_some(start)
    })
}

pub(super) fn anchors<'a>(
    evidence: impl IntoIterator<Item = Option<(&'a str, &'a [Name])>>,
    ranked: &[usize],
    query: &str,
) -> Vec<usize> {
    let query: String = query
        .chars()
        .take(2048)
        .flat_map(char::to_lowercase)
        .collect();
    if query.is_empty() {
        return Vec::new();
    }
    let evidence: Vec<_> = evidence.into_iter().collect();
    let mut groups = BTreeMap::new();
    // Choose the strongest already-ranked observation per scoped identity;
    // still allow a literal match when the lexical lane had no ranking.
    for index in ranked.iter().copied().chain((0..evidence.len()).rev()) {
        let Some((timeline, names)) = evidence[index] else {
            continue;
        };
        for name in names {
            groups
                .entry(name.text.as_str())
                .or_insert_with(BTreeMap::new)
                .entry((timeline, name.identity.as_str()))
                .or_insert(index);
        }
    }
    // A short name can occur inside a different, longer name. It counts only
    // if it also has an occurrence not fully covered by a longer one. Record
    // coverage before filtering ambiguous names: ambiguity in a full mention
    // is not evidence that the player meant the shorter name instead.
    let mut longest_end = vec![0; query.len()];
    for name in groups.keys().copied() {
        for offset in mentions(&query, name) {
            longest_end[offset] = longest_end[offset].max(offset + name.len());
        }
    }
    let mut earlier_end = 0;
    for end in &mut longest_end {
        let next_end = earlier_end.max(*end);
        if *end <= earlier_end {
            *end = 0;
        }
        earlier_end = next_end;
    }
    let mut independent: Vec<_> = groups
        .into_iter()
        .filter(|(_, identities)| identities.len() <= MAX_AMBIGUITY)
        .filter_map(|(name, identities)| {
            mentions(&query, name)
                .find(|&offset| longest_end[offset] == offset + name.len())
                .map(|offset| (offset, identities))
        })
        .collect();
    independent.sort_unstable_by_key(|(offset, _)| *offset);

    let mut covered = HashSet::new();
    let mut picked = HashSet::new();
    let mut primary = Vec::new();
    let mut additional = Vec::new();
    for (identity, index) in independent
        .into_iter()
        .flat_map(|(_, identities)| identities)
    {
        if !covered.insert(identity) {
            // A second name can point to a different sighting of the same
            // object. Keep it eligible after distinct scoped objects.
            if !picked.contains(&index) {
                additional.push(index);
            }
        } else if picked.insert(index) {
            primary.push(index);
            if primary.len() == MAX_ANCHORS {
                return primary;
            }
        }
    }
    primary.extend(
        additional
            .into_iter()
            .filter(|&index| picked.insert(index))
            .take(MAX_ANCHORS - primary.len()),
    );
    primary
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(raw: Value) -> Vec<Name> {
        let mut out = Vec::new();
        collect(raw.as_object().unwrap(), &["belt".into()], &mut out);
        out
    }

    #[test]
    fn memory_named_anchors_bind_display_names_and_full_identifiers() {
        let first = names(json!({"item_id":"a_1","name":"Amber Key"}));
        let second = names(json!({"item_id":"m_2","label":"月光凝露"}));
        let report = names(json!({"notice_id":5,"note":"Amber Key 月光凝露"}));
        let rows = [
            Some(("room", first.as_slice())),
            Some(("room", second.as_slice())),
            Some(("room", report.as_slice())),
        ];
        assert_eq!(
            anchors(rows, &[2, 1, 0], "先用月光凝露，再与 AMBER KEY 比对"),
            [1, 0]
        );
        assert_eq!(anchors(rows, &[1, 0], "是否见过m_2？"), [1]);
        assert!(anchors(rows, &[1, 0], "m_2_extra, unamber keyboard").is_empty());
    }

    #[test]
    fn memory_named_anchors_do_not_choose_a_winner_across_ambiguous_scopes() {
        let x = names(json!({"id":7,"name":"松木盒"}));
        let y = names(json!({"id":8,"name":"松木盒"}));
        let rows = [
            Some(("hall", x.as_slice())),
            Some(("hall", x.as_slice())), // another revision of the same identity
            Some(("gallery", x.as_slice())),
            Some(("hall", y.as_slice())),
        ];
        let picked = anchors(rows[..3].iter().copied(), &[1, 0, 2], "松木盒");
        assert_eq!(picked.len(), 2);
        assert!(picked.contains(&1) && picked.contains(&2));
        assert!(anchors(rows, &[0, 1, 2, 3], "松木盒").is_empty());
    }

    #[test]
    fn memory_named_anchors_ignore_embedded_names_but_keep_separate_mentions() {
        let long = names(json!({"id":1,"name":"旧琥珀门票"}));
        let short = names(json!({"id":2,"name":"琥珀"}));
        let same_name = names(json!({"id":3,"name":"旧琥珀门票"}));
        let rows = [
            Some(("hall", long.as_slice())),
            Some(("hall", short.as_slice())),
        ];
        assert_eq!(anchors(rows, &[1, 0], "旧琥珀门票呢？"), [0]);
        assert_eq!(anchors(rows, &[1, 0], "琥珀呢？"), [1]);
        assert_eq!(anchors(rows, &[1, 0], "旧琥珀门票和琥珀在哪？"), [0, 1]);
        assert_eq!(anchors(rows, &[1, 0], "琥珀还有旧琥珀门票呢？"), [1, 0]);

        // An ambiguous full name is not an independent mention of its substring.
        let ambiguous = [
            rows[0],
            rows[1],
            Some(("attic", long.as_slice())),
            Some(("hall", same_name.as_slice())),
        ];
        assert!(anchors(ambiguous, &[0, 1, 2, 3], "旧琥珀门票呢？").is_empty());

        let english = names(json!({"id":4,"name":"Broken Amber Key"}));
        let nested = names(json!({"id":5,"name":"Amber Key"}));
        let rows = [
            Some(("hall", english.as_slice())),
            Some(("hall", nested.as_slice())),
        ];
        assert_eq!(anchors(rows, &[1, 0], "Find the BROKEN AMBER KEY."), [0]);
        assert_eq!(
            anchors(
                rows,
                &[1, 0],
                "Compare the Broken Amber Key with the Amber Key."
            ),
            [0, 1]
        );
    }

    #[test]
    fn memory_named_anchors_defer_extra_sightings_only_within_the_same_scope() {
        let current = names(json!({"id":"hatch_a","name":"琥珀舱门"}));
        let alias = names(json!({"id":"hatch_a","label":"渡讯牌"}));
        let other = names(json!({"id":"bell_c","name":"白铜铃"}));
        let rows = [
            Some(("hall", current.as_slice())),
            Some(("hall", alias.as_slice())),
            Some(("shed", alias.as_slice())),
            Some(("hall", other.as_slice())),
        ];
        assert_eq!(
            anchors(rows, &[0, 1, 2, 3], "琥珀舱门、渡讯牌、白铜铃"),
            [0, 2, 3, 1]
        );
        assert_eq!(anchors(rows, &[0, 1, 2, 3], "以前见过渡讯牌吗？"), [1, 2]);
        let relocated = {
            let mut out = Vec::new();
            collect(
                json!({"id":"hatch_a","name":"渡讯牌"}).as_object().unwrap(),
                &["exhibits".into()],
                &mut out,
            );
            out
        };
        assert_eq!(
            anchors(
                [rows[0], rows[1], Some(("hall", &relocated)), rows[3]],
                &[0, 1, 2, 3],
                "琥珀舱门、渡讯牌、白铜铃"
            ),
            [0, 2, 3, 1]
        );
    }
}
