//! Bounded retrieval priority for a literal name on a directly observed entity.
#[cfg(test)]
use crate::provider::memory_observation::entity_key;
use crate::{
    fx::{FxHashMap, FxHashSet},
    provider::{
        memory_mentions::IndependentMentions,
        memory_observation::{seen_entity_key, seen_get, SeenVal},
    },
};
#[cfg(test)]
use serde_json::{Map, Value};
use std::{borrow::Cow, sync::Arc};

const MAX_NAMES_PER_RECORD: usize = 16;
const MAX_AMBIGUITY: usize = 2;
const MAX_ANCHORS: usize = 4;

pub(super) struct Name {
    identity: Arc<str>,
    text: String,
}

pub(super) struct NameQuery(String);

impl NameQuery {
    pub(super) fn new(query: &str) -> Self {
        Self(
            query
                .chars()
                .take(2048)
                .flat_map(char::to_lowercase)
                .collect(),
        )
    }

    // Substring membership is only a necessary condition. Keep ambiguous and
    // nested names for the shared boundary and coverage check in anchors().
    fn candidate(&self, text: &str) -> Option<String> {
        // Literal Han labels and lowercase ASCII ids need no temporary String
        // for the common negative check. Other scripts retain full case folding.
        if text.chars().all(|c| match c {
            '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' => true,
            _ => c.is_ascii() && !c.is_ascii_uppercase(),
        }) {
            return self.0.contains(text).then(|| text.to_owned());
        }
        let lower = text.to_lowercase();
        self.0.contains(&lower).then_some(lower)
    }

    pub(super) fn record(&self) -> RecordNames<'_> {
        RecordNames {
            query: self,
            remaining: MAX_NAMES_PER_RECORD,
            matches: Vec::new(),
        }
    }
}

pub(super) struct RecordNames<'q> {
    query: &'q NameQuery,
    remaining: usize,
    pub(super) matches: Vec<Name>,
}

impl RecordNames<'_> {
    pub(super) fn collect_seen(&mut self, fields: &[(Cow<'_, str>, SeenVal<'_>)], path: &[&str]) {
        if self.remaining == 0 || self.query.0.is_empty() {
            return;
        }
        let Some((id_field, id)) = seen_entity_key(fields) else {
            return;
        };
        let mut shared_id: Option<Arc<str>> = None;
        for text in [
            seen_get(fields, "name"),
            seen_get(fields, "label"),
            Some(id),
        ]
        .into_iter()
        .flatten()
        .filter_map(SeenVal::as_str)
        .filter(|text| text.len() <= 96)
        .map(str::trim)
        .filter(|text| text.chars().nth(1).is_some())
        {
            if self.remaining == 0 {
                return;
            }
            // The cap applies before filtering, even for unrelated names.
            self.remaining -= 1;
            let Some(text) = self.query.candidate(text) else {
                continue;
            };
            let identity = shared_id
                .get_or_insert_with(|| {
                    serde_json::to_string(&(path, id_field, id))
                        .expect("serializable entity identity")
                        .into()
                })
                .clone();
            self.matches.push(Name { identity, text });
        }
    }
}

#[cfg(test)]
pub(super) fn collect(fields: &Map<String, Value>, path: &[&str], out: &mut Vec<Name>) {
    if out.len() == MAX_NAMES_PER_RECORD {
        return;
    }
    let Some((id_field, id)) = entity_key(fields) else {
        return;
    };
    let mut shared_id: Option<Arc<str>> = None;
    for text in [fields.get("name"), fields.get("label"), Some(id)]
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|text| text.len() <= 96 && text.trim().chars().count() >= 2)
    {
        if out.len() == MAX_NAMES_PER_RECORD {
            return;
        }
        let identity = shared_id
            .get_or_insert_with(|| {
                serde_json::to_string(&(path, id_field.as_str(), id))
                    .expect("serializable entity identity")
                    .into()
            })
            .clone();
        let trimmed = text.trim();
        let lowered = if trimmed.is_ascii() {
            trimmed.to_ascii_lowercase()
        } else {
            trimmed.to_lowercase()
        };
        out.push(Name {
            identity,
            text: lowered,
        });
    }
}

struct IdentityGroup<'a> {
    items: [((&'a str, &'a str), usize); MAX_AMBIGUITY],
    len: u8, // 0..=2 valid items; 3 = exceeded MAX_AMBIGUITY
}

impl<'a> Default for IdentityGroup<'a> {
    fn default() -> Self {
        Self {
            items: [(("", ""), 0); MAX_AMBIGUITY],
            len: 0,
        }
    }
}

impl<'a> IdentityGroup<'a> {
    #[inline]
    fn insert_first(&mut self, key: (&'a str, &'a str), index: usize) {
        let n = usize::from(self.len);
        if n > MAX_AMBIGUITY {
            return;
        }
        for &(existing, _) in &self.items[..n] {
            if existing == key {
                return;
            }
        }
        if n < MAX_AMBIGUITY {
            self.items[n] = (key, index);
        }
        self.len += 1;
    }

    #[inline]
    fn sorted_slice(&mut self) -> Option<&[((&'a str, &'a str), usize)]> {
        let n = usize::from(self.len);
        if n > MAX_AMBIGUITY {
            return None;
        }
        if n == 2 && self.items[0].0 > self.items[1].0 {
            self.items.swap(0, 1);
        }
        Some(&self.items[..n])
    }
}

pub(super) fn anchors<'a>(
    evidence: impl IntoIterator<Item = Option<(&'a str, &'a [Name])>>,
    ranked: &[usize],
    query: &NameQuery,
) -> Vec<usize> {
    if query.0.is_empty() {
        return Vec::new();
    }
    let evidence: Vec<_> = evidence.into_iter().collect();
    if evidence.iter().flatten().all(|(_, names)| names.is_empty()) {
        return Vec::new();
    }
    let mut groups: FxHashMap<&str, IdentityGroup<'_>> =
        FxHashMap::with_capacity_and_hasher(32, Default::default());
    // Choose the strongest already-ranked observation per scoped identity;
    // still allow a literal match when the lexical lane had no ranking.
    for index in ranked.iter().copied().chain((0..evidence.len()).rev()) {
        let Some((timeline, names)) = evidence[index] else {
            continue;
        };
        for name in names {
            groups
                .entry(name.text.as_str())
                .or_default()
                .insert_first((timeline, name.identity.as_ref()), index);
        }
    }
    // A short name can occur inside a different, longer name. It counts only
    // if it also has an occurrence not fully covered by a longer one. Record
    // coverage before filtering ambiguous names: ambiguity in a full mention
    // is not evidence that the player meant the shorter name instead.
    let mentions = IndependentMentions::new(&query.0, groups.keys().copied());
    let mut independent: Vec<_> = groups
        .iter_mut()
        .filter_map(|(&name, group)| {
            let items = group.sorted_slice()?;
            mentions.first(name).map(|offset| (offset, items))
        })
        .collect();
    independent.sort_unstable_by_key(|(offset, _)| *offset);

    let mut covered = FxHashSet::default();
    let mut picked = FxHashSet::default();
    let mut primary = Vec::new();
    let mut additional = Vec::new();
    for &(identity, index) in independent
        .into_iter()
        .flat_map(|(_, identities)| identities.iter())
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
    use serde_json::json;

    fn anchors<'a>(
        evidence: impl IntoIterator<Item = Option<(&'a str, &'a [Name])>>,
        ranked: &[usize],
        query: &str,
    ) -> Vec<usize> {
        super::anchors(evidence, ranked, &NameQuery::new(query))
    }

    fn names(raw: Value) -> Vec<Name> {
        let mut out = Vec::new();
        collect(raw.as_object().unwrap(), &["belt"], &mut out);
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
                &["exhibits"],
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
