//! Query bindings over the already-authorized historical entity index.
use crate::provider::{
    memory_lookup_request::{Comparison, Statistic},
    memory_mentions::{position_pair, IndependentMentions},
    memory_observation::entity_key,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

const MAX_BYTES: usize = 2 * 1024;
const MAX_GROUPS: usize = 8;

pub(super) fn statistic_intro(stat: Statistic) -> &'static str {
    if matches!(stat, Statistic::Compare(_)) {
        "\nUse only each target's own last three direct observations in this epoch. Check both identities and the requested field against the originals. `observed_statistic` scores its named field by public ID, not question order. Report ties. If either window or field is incomplete or ambiguous, answer unknown. Never use prior replies, extrapolate beyond these windows or act. "
    } else {
        "\nOnly use this target's requested recent direct observations, numbered from 1 (oldest) within this window, not by revision or object ID. Check the requested field against the original records. `observed_statistic` only describes its named field. If evidence is incomplete or ambiguous, answer unknown. Never use prior replies, extrapolate to the whole epoch or act. "
    }
}

pub(super) fn statistic_guidance(stat: Statistic) -> &'static str {
    match stat {
        Statistic::Compare(Comparison::LargestChange) => "Compare the largest absolute change between adjacent readings of the same target, not the whole range.",
        Statistic::Compare(Comparison::LargestDrop) => "Compare the largest adjacent decrease per target. If both scores are zero, neither dropped.",
        Statistic::Compare(Comparison::SmallerRange) => "Compare highest minus lowest within each window. The smaller range leads.",
        Statistic::Compare(Comparison::FirstAbove(_)) => "Compare the earliest observed revisions strictly above the threshold, not local ordinals. Null means not observed above it in that complete window. Do not claim an actual crossing time.",
        Statistic::Extrema => "For a value, read it from the indicated records. For an occurrence, report all tied positions.",
        Statistic::LargestChange => "Compare absolute changes between adjacent readings only. Report all tied intervals and distinguish increases from decreases. Zero with no intervals means no change.",
        Statistic::FirstAbove(_) => "Find the first reading strictly above the threshold, including position 1. A null first_above in a complete comparison means none exceeded it, not missing data.",
    }
}

pub(super) const ENDPOINT_GUIDANCE: &str = "\nUse only the supplied pair of first and last direct observations recorded for this target in this epoch. If the pair or requested field is missing or ambiguous, answer unknown. Compare the endpoints only: equal values do not rule out intermediate changes. Do not infer a trend or current value, use a previous reply as evidence, or act.";

pub(super) const RECENT_PAIR_GUIDANCE: &str = "\nUse only the two most recent direct observations recorded for this target in this epoch, older then newer. Equal readings at different revisions still count twice. For change compare newer against older. If either observation or requested field is missing or ambiguous, answer unknown. Do not infer a trend or current state, use a previous reply as evidence, or act.";

pub(super) const TREND_GUIDANCE: &str = "\nUse only the requested number of recent direct observations of this target in this epoch, oldest first. If the sequence or requested field is incomplete or ambiguous, answer unknown. Compare each adjacent pair; `observed_steps`, if present, only compares its named field. A tie breaks a strict rise or fall. Distinguish a reversal returning to the first reading from no change. Do not extrapolate beyond these readings, use previous replies as evidence, or act.";

pub(super) const LATEST_PAIR_GUIDANCE: &str = "\nFor each distinct target, use its own latest direct observation of the requested field, not the last two rows or a previous reply. Answer in the player's requested order, not observation order. If a target, field or chronology is ambiguous or unsupported, say unknown; do not infer a current value or act.";

pub(super) const FOLLOWUP_GUIDANCE: &str = "\nFor a short follow-up, identify the field from the immediately preceding completed player question only, or the last N player questions when the prior_dialogue envelope has linked_questions=N. Resolve 'the other' relative to the latest target. A previous reply is not evidence. Use only direct observations for the new target. If ambiguous, ask which object or field; if unsupported, reply unknown. Do not borrow a value or act.";

pub(super) const NUMBER_GUIDANCE: &str = "\nFor this value question, use direct evidence for the requested object only. A display number or position is not a value. If unsupported, reply unknown in the requested format; do not borrow another object's value, claim the object cannot exist, or act.";

pub(super) const OBSERVED_IDENTITY_GUIDANCE: &str = "\nAnswer only from directly observed identities. The question itself is not evidence. If no observation supports the requested description, reply unknown in the requested format; do not borrow another object's number or act.";

pub(super) const GUIDANCE: &str = "\nFor a historical answer, `query_observed_matches` maps a literal question term to earlier identifiers. Use original observations for evidence that is not indexed.";
pub(super) const LIST_GUIDANCE: &str = "\nFor an ordered list, bind each requested item separately and answer in the player's requested order and format. An approximate mention is only a candidate, not an observed alias. When asked for comma-separated numbers only, put only those numbers separated by commas in reply_text (or the requested unknown response).";
pub(super) const INCOMPLETE_LIST_GUIDANCE: &str = "\nAn ordered history answer requires separate observed support for EVERY requested item. `unmatched_list_terms` identifies terms without an index hit; check the original observations for an equivalent. If even one item lacks evidence, put only the requested unknown response in reply_text. Do not substitute identifiers from other items.";

pub(super) fn append_matches(
    data: &mut serde_json::Map<String, Value>,
    note: &mut String,
    matches: Vec<Value>,
) {
    if matches.is_empty() {
        return;
    }
    if matches
        .iter()
        .any(|row| row.get("approximate_mention").is_some())
    {
        note.push_str(LIST_GUIDANCE);
    }
    data.insert("query_observed_matches".into(), Value::Array(matches));
    note.push_str(GUIDANCE);
}

fn mentions_list_order(normalized: &str) -> bool {
    ["分别", "依次", "in order", "in that order", "respectively"]
        .iter()
        .any(|v| normalized.contains(v))
}

pub(super) fn requires_complete_list(query: &str) -> bool {
    let prefix: String = query
        .chars()
        .take(2048)
        .flat_map(char::to_lowercase)
        .collect();
    mentions_list_order(&prefix)
        && [
            "少一",
            "缺证据",
            "任何一项",
            "if either",
            "if any",
            "only if both",
            "only if all",
        ]
        .iter()
        .any(|v| prefix.contains(v))
}

pub(super) fn unmatched_list_terms(
    index: &[Value],
    matches: &[Value],
    command: &str,
) -> Vec<String> {
    let prefix: String = command.chars().take(2048).collect();
    prefix
        .split('、')
        .skip(1)
        .take(4)
        .filter_map(|segment| {
            let term = segment
                .split(['，', '。', '；', '？', ',', ';', '?'])
                .next()?
                .trim();
            let len = term.chars().count();
            if !(2..=8).contains(&len)
                || !term.chars().all(|c| matches!(c, '\u{3400}'..='\u{9fff}'))
                || matches.iter().any(|row| {
                    row["approximate_mention"]
                        .as_str()
                        .is_some_and(|mention| term.starts_with(mention))
                })
            {
                return None;
            }
            let indexed = index.iter().any(|row| {
                row["entity"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .any(|(_, v)| {
                        v.as_str()
                            .is_some_and(|text| text.chars().count() >= 2 && term.starts_with(text))
                    })
            });
            (!indexed).then(|| term.to_owned())
        })
        .collect()
}

pub(super) fn query_observed_matches(index: &[Value], query: &str) -> Vec<Value> {
    let query: String = query
        .chars()
        .take(2048)
        .flat_map(char::to_lowercase)
        .collect();
    let explicit_order = mentions_list_order(&query);
    let pair = (!explicit_order).then(|| position_pair(&query)).flatten();
    let ordered = explicit_order || pair.is_some();
    // Most indexed values are never requested. Keep identities borrowed until
    // a term survives disambiguation, ordering and the group limit.
    type Identity<'a> = (&'a Value, &'a str, &'a Value);
    let mut terms = BTreeMap::<(&str, &str, &str), Vec<Identity<'_>>>::new();
    for row in index {
        let fields = row["entity"]
            .as_object()
            .expect("index entity is an object");
        let Some((id_field, id)) = entity_key(fields) else {
            continue; // An ambiguous identity is not a literal identifier hit.
        };
        let part = row["part"].as_str().expect("index part is a string");
        for (field, value) in fields {
            let Some(text) = value
                .as_str()
                .filter(|v| v.len() <= 96 && v.chars().nth(1).is_some())
            else {
                continue;
            };
            let ids = terms.entry((part, field, text)).or_default();
            let identity = (&row["timeline"], id_field.as_str(), id);
            if !ids.contains(&identity) {
                ids.push(identity);
            }
        }
    }
    let normalized: Vec<_> = terms
        .keys()
        .map(|&(_, _, value)| value.to_lowercase())
        .collect();
    let mentions = IndependentMentions::new(&query, &normalized);
    let offsets: Vec<_> = normalized
        .iter()
        .map(|value| mentions.first(value))
        .collect();
    let exact_fields: HashSet<_> = terms
        .keys()
        .zip(&offsets)
        .filter_map(|(&(part, field, _), offset)| offset.map(|_| (part, field)))
        .collect();
    let mut matched = Vec::new();
    for ((&(part, field, value), ids), exact) in terms.iter().zip(offsets) {
        let mut related = None;
        if ordered && exact.is_none() && exact_fields.contains(&(part, field)) {
            if let Some(head) = value
                .chars()
                .next()
                .filter(|c| matches!(*c, '\u{3400}'..='\u{9fff}'))
            {
                // A reduplicated term is a weak lexical cue only. Keep the
                // actual observed spelling, and never choose between labels.
                let mention = format!("{head}{head}");
                if let Some(offset) = mentions.first_outside_exact(&mention).filter(|_| {
                    // In an implicit pair the *other requested label* must be
                    // literal, not merely any matching word from the question.
                    if let Some((left, right)) = pair {
                        let other = if mention == left {
                            right
                        } else if mention == right {
                            left
                        } else {
                            return false;
                        };
                        if !terms.contains_key(&(part, field, other))
                            || mentions.first(other).is_none()
                        {
                            return false;
                        }
                    }
                    !terms.keys().any(|(domain, attribute, other)| {
                        *domain == part
                            && *attribute == field
                            && *other != value
                            && other.starts_with(head)
                    })
                }) {
                    related = Some((offset, mention));
                }
            }
        }
        if let Some(offset) = exact.or_else(|| related.as_ref().map(|(offset, _)| *offset)) {
            matched.push((offset, part, field, value, ids, related));
        }
    }
    if ordered {
        matched.sort_by_key(|(offset, ..)| *offset);
    }
    let mut remaining = MAX_BYTES - 1;
    matched
        .into_iter()
        .filter_map(|(_, part, field, value, ids, related)| {
            let identities = ids.iter().map(|&(timeline, id_field, id)| {
                json!({"timeline":timeline,"id_field":id_field,"id":id})
            }).collect();
            let mut row = json!({"part":part,"field":field,"value":value});
            row["identities"] = Value::Array(identities);
            if let Some((_, mention)) = related {
                row["approximate_mention"] = Value::String(mention);
            }
            let bytes = row.to_string().len() + 1;
            remaining = remaining.checked_sub(bytes)?;
            Some(row)
        })
        .take(MAX_GROUPS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_lookup_preserves_exact_values_and_all_scoped_identities() {
        let row = |part, timeline, entity| json!({"part":part,"timeline":timeline,"entity":entity});
        let index = [
            row(
                "machine",
                "here",
                json!({"cog_id":1,"label":"月亮","color":"red"}),
            ),
            row("machine", "archive", json!({"cog_id":1,"label":"月亮"})),
            row("machine", "here", json!({"cog_id":2,"label":"月亮"})),
            row(
                "machine",
                "here",
                json!({"cog_id":3,"label":"日光","color":"green"}),
            ),
            row(
                "machine",
                "here",
                json!({"cog_id":4,"station_id":5,"label":"月亮"}),
            ),
        ];
        let matches = query_observed_matches(&index, "unused infrared model; 月亮 与 GREEN");
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0]["value"], "green");
        assert_eq!(matches[0]["identities"][0]["id"], 3);
        assert_eq!(matches[1]["value"], "月亮");
        assert_eq!(
            matches[1]["identities"],
            json!([
                {"timeline":"here","id_field":"cog_id","id":1},
                {"timeline":"archive","id_field":"cog_id","id":1},
                {"timeline":"here","id_field":"cog_id","id":2},
            ]),
        );
    }

    #[test]
    fn ordered_lookup_refuses_a_competing_spelling_and_keeps_real_labels() {
        let row =
            |id, label| json!({"part":"garden","timeline":null,"entity":{"id":id,"label":label}});
        let mut sightings = vec![row(2, "松树"), row(5, "银杏")];
        let matches = query_observed_matches(&sightings, "松松和银杏分别是几号？");
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0]["value"], "松树");
        assert_eq!(matches[0]["approximate_mention"], "松松");
        assert_eq!(matches[1]["value"], "银杏");
        assert!(query_observed_matches(&sightings, "松松和梅梅分别是几号？").is_empty());
        sightings.push(row(3, "松果"));
        let matches = query_observed_matches(&sightings, "松松和银杏分别是几号？");
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0]["value"], "银杏");
    }

    #[test]
    fn position_followup_binds_in_player_order_without_promoting_a_nickname() {
        let row =
            |id, name| json!({"part":"garden","timeline":null,"entity":{"id":id,"name_zh":name}});
        let mut index = vec![row(1, "松树"), row(2, "银杏")];
        for query in ["松松在什么位置；银杏呢？", "松松和银杏在哪？"] {
            let hits = query_observed_matches(&index, query);
            assert_eq!(hits.len(), 2);
            assert_eq!(hits[0]["value"], "松树");
            assert_eq!(hits[0]["approximate_mention"], "松松");
            assert_eq!(hits[1]["value"], "银杏");
        }
        let reverse = query_observed_matches(&index, "银杏在哪；松松呢？");
        assert_eq!(reverse[0]["value"], "银杏");
        assert_eq!(reverse[1]["approximate_mention"], "松松");
        for q in [
            "松松在哪？",
            "松松在哪；桂花呢？",
            "松松在哪；银杏呢？打开它",
            "松松、银杏、桂花在哪？",
        ] {
            assert!(query_observed_matches(&index, q)
                .iter()
                .all(|hit| hit.get("approximate_mention").is_none()));
        }
        index.push(row(3, "松果"));
        assert_eq!(
            query_observed_matches(&index, "松松在哪；银杏呢？").len(),
            1
        );
    }

    #[test]
    fn ordered_lookup_never_borrows_characters_from_exact_labels() {
        let row =
            |id, label| json!({"part":"garden","timeline":null,"entity":{"id":id,"label":label}});
        let index = [row(1, "雪松"), row(2, "松树"), row(3, "银杏")];
        let labels = |query| {
            query_observed_matches(&index, query)
                .into_iter()
                .map(|r| r["value"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            labels("雪松松动了吗？银杏还在吗？请分别回答。"),
            ["雪松", "银杏"]
        );
        assert_eq!(
            labels("雪松松动了吗？银杏和松松分别是几号？"),
            ["雪松", "银杏", "松树"]
        );
        assert_eq!(
            labels("雪松松松和银杏分别是几号？"),
            ["雪松", "松树", "银杏"]
        );
        // A weak mention can also end inside a different exact field.
        let mut index = index;
        index[0]["entity"]["zone"] = json!("松林");
        let hits = query_observed_matches(&index, "银杏、松松林分别在哪里？");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[1]["value"], "松林");
    }

    #[test]
    #[ignore = "manual paired release benchmark"]
    fn perf_prompt_entity_bindings() {
        let rows: Vec<_> = (0..16).map(|i| json!({"part":"lab", "timeline":"room", "entity":{
            "id":format!("gauge-{i}"), "label":format!("仪表{i}号"), "color":format!("tone-{i}"),
            "unit":"kPa", "reading":i + 9
        }})).collect();
        for (name, query, count) in [
            ("absent", "之前看到了什么？", 0),
            ("pair", "仪表15号和仪表3号的读数分别是多少？", 2),
            ("shared", "Which ones used kPa?", 1),
        ] {
            let result = query_observed_matches(&rows, query);
            assert_eq!(result.len(), count);
            if name == "shared" {
                assert_eq!(result[0]["identities"].as_array().unwrap().len(), 16);
            }
            crate::provider::perf::measure(&format!("bindings-{name}"), 1000, || {
                std::hint::black_box(query_observed_matches(&rows, std::hint::black_box(query)));
            });
        }
    }

    #[test]
    fn ordered_lookup_ranks_whole_phrases_and_not_an_earlier_substring() {
        let sightings = [
            json!({"part":"garden","entity":{"id":2,"label":"red"}}),
            json!({"part":"garden","entity":{"id":5,"label":"white pine"}}),
        ];
        let matches = query_observed_matches(
            &sightings,
            "Not infrared. White Pine and red, respectively.",
        );
        assert_eq!(matches[0]["value"], "white pine");
        assert_eq!(matches[1]["value"], "red");
    }

    #[test]
    fn literal_lookup_keeps_ambiguous_full_names_and_independent_other_fields() {
        let row = |id, name, color| json!({"part":"gallery","entity":{"id":id,"name":name,"color":color}});
        let index = [
            row(1, "Amber Key", "silver"),
            row(2, "Broken Amber Key", "orange"),
            row(3, "Broken Amber Key", "white"),
            row(4, "Map", "green"),
        ];
        let hits = query_observed_matches(&index, "What about the Broken Amber Key and green?");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0]["value"], "green");
        assert_eq!(hits[1]["value"], "Broken Amber Key");
        assert_eq!(hits[1]["identities"].as_array().unwrap().len(), 2);
        let hits = query_observed_matches(&index, "Broken Amber Keyboard");
        assert!(hits.is_empty());
    }

    #[test]
    fn explicit_missing_terms_do_not_treat_an_observed_spelling_as_absent() {
        let index = [json!({"part":"garden","entity":{"id":2,"label":"松树"}})];
        let query = "依次找银杏、松树、月桂；少一项都答未知。";
        assert!(requires_complete_list(query));
        assert_eq!(
            unmatched_list_terms(&index, &query_observed_matches(&index, query), query),
            ["月桂"]
        );
        assert!(!requires_complete_list(
            "分别找银杏、松树，缺哪个就跳过哪个。"
        ));
    }
}
