//! Hybrid retrieval over an already-authorized candidate pool, oldest first.
use super::{memory_graph, memory_rank};
use crate::provider::{
    memory_remote::{RemoteRecall, VectorMatches},
    store::{is_assistant_memory_note, MEMORY_HISTORY_LIMIT},
};
#[cfg(test)]
use std::collections::HashSet;

#[path = "memory_goal_ranks.rs"]
mod goal_ranks;
#[path = "memory_prompt_diversity.rs"]
mod prompt_diversity;
pub(super) use goal_ranks::GoalRanks;

#[cfg(test)]
use memory_rank::{query_terms, tokens};

const MAX_RECORDS: usize = 24;
const RECENT_RECORDS: usize = 8;
const MAX_BYTES: usize = 12 * 1024;
const MAX_DISTINCT_BACKFILL: usize = 4;
const MAX_ASSISTANT_NOTES_WITH_EVIDENCE: usize = RECENT_RECORDS / 2;
const MIN_VECTOR_RANK_FOR_RECENCY_TRADEOFF: usize = 16;

#[derive(Clone, Copy)]
enum Priority {
    Recent,
    RankedDistinct,
    DistinctBackfill,
    Fill,
}

#[derive(serde::Deserialize)]
struct BorrowedNote<'a> {
    #[serde(borrow)]
    assistant_note: std::borrow::Cow<'a, str>,
    #[serde(default, borrow)]
    timeline: std::borrow::Cow<'a, str>,
}

fn extract_assistant_note(
    raw: &str,
) -> Option<(std::borrow::Cow<'_, str>, std::borrow::Cow<'_, str>)> {
    use std::borrow::Cow;
    if !raw.as_bytes().contains(&b'\\') {
        if let Some(rest) = raw.strip_prefix(r#"{"assistant_note":""#) {
            if let Some(q) = rest.find('"') {
                let note = rest[..q].trim();
                if note.is_empty() {
                    return None;
                }
                let tail = &rest[q + 1..];
                if tail == "}" {
                    return Some((Cow::Borrowed(""), Cow::Borrowed(note)));
                }
                if let Some(tl) = tail
                    .strip_prefix(r#","timeline":""#)
                    .and_then(|s| s.strip_suffix("\"}"))
                {
                    return Some((Cow::Borrowed(tl), Cow::Borrowed(note)));
                }
            }
        }
    }
    let parsed: BorrowedNote<'_> = serde_json::from_str(raw).ok()?;
    let trimmed = parsed.assistant_note.trim();
    if trimmed.is_empty() {
        return None;
    }
    let note = match parsed.assistant_note {
        Cow::Borrowed(s) => Cow::Borrowed(s.trim()),
        Cow::Owned(s) => Cow::Owned(s.trim().to_owned()),
    };
    Some((parsed.timeline, note))
}

fn subsumes_note(
    longer: &(std::borrow::Cow<'_, str>, std::borrow::Cow<'_, str>),
    shorter: &(std::borrow::Cow<'_, str>, std::borrow::Cow<'_, str>),
) -> bool {
    let (hay, needle) = (longer.1.as_ref(), shorter.1.as_ref());
    let nlen = needle.len();
    if longer.0 != shorter.0 || hay.len() <= nlen || needle.chars().count() < 4 {
        return false;
    }
    let hay_bytes = hay.as_bytes();
    let needle_bytes = needle.as_bytes();
    for pos in 0..=(hay.len() - nlen) {
        if !hay.is_char_boundary(pos) || !hay.is_char_boundary(pos + nlen) {
            continue;
        }
        if !hay_bytes[pos..pos + nlen].eq_ignore_ascii_case(needle_bytes) {
            continue;
        }
        let end = pos + nlen;
        let left_ok = pos == 0 || !hay_bytes[pos - 1].is_ascii_alphanumeric();
        let right_ok = end == hay.len() || !hay_bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
    }
    false
}

#[cfg(test)]
pub(super) fn select(candidates: Vec<String>, query: Option<&str>) -> Vec<String> {
    select_hybrid(candidates, query.unwrap_or(""), "", None)
}

pub(super) enum Ranking<'a, 'r> {
    Local,
    Remote(&'a RemoteRecall<'r>, Option<&'a mut GoalRanks>),
    Continue(&'a GoalRanks),
}

#[cfg(test)]
pub(super) fn select_hybrid(
    candidates: Vec<String>,
    query: &str,
    reference_state: &str,
    remote: Option<&RemoteRecall<'_>>,
) -> Vec<String> {
    select_ranked(
        candidates,
        query,
        reference_state,
        remote.map_or(Ranking::Local, |remote| Ranking::Remote(remote, None)),
    )
}

pub(super) fn select_ranked(
    candidates: Vec<String>,
    query: &str,
    reference_state: &str,
    ranking: Ranking<'_, '_>,
) -> Vec<String> {
    let (remote, vector_capture, rerank_capture, previous) = match ranking {
        Ranking::Remote(remote, capture) if !query.trim().is_empty() => {
            let (vector_capture, rerank_capture) = capture.map_or((None, None), |r| {
                (
                    Some((
                        &mut r.vector,
                        &mut r.clauses,
                        &mut r.clause_cluster,
                        &mut r.scouted_head,
                    )),
                    Some(&mut r.reranked),
                )
            });
            (Some(remote), vector_capture, rerank_capture, None)
        }
        Ranking::Continue(record) => (None, None, None, Some(record)),
        _ => (None, None, None, None),
    };
    let has_external = remote.is_some() || previous.is_some();
    select_core(
        candidates,
        query,
        reference_state,
        has_external.then_some(|records: &[String]| {
            if let Some(previous) = previous {
                return previous.replay_vector(records);
            }
            let vectors = remote
                .filter(|_| records.len() > RECENT_RECORDS)
                .map_or_else(VectorMatches::default, |remote| {
                    remote.vector_matches(query, records)
                });
            if let Some((primary, clauses, cluster, scout)) = vector_capture {
                *primary = goal_ranks::capture(records, &vectors.primary);
                *clauses = goal_ranks::capture(records, &vectors.clauses);
                *cluster = vectors
                    .clause_cluster
                    .map(|indices| goal_ranks::capture_cluster(records, indices));
                *scout = vectors
                    .scouted_head
                    .map(|i| goal_ranks::capture_head(records, i));
            }
            vectors
        }),
        has_external.then_some(|records: &[String], ranked: &mut [usize]| {
            if let Some(previous) = previous {
                previous.replay_rerank(records, ranked);
                !previous.reranked.is_empty()
            } else if let Some(remote) = remote.filter(|_| records.len() > RECENT_RECORDS) {
                let count = remote.rerank(query, records, ranked);
                if let Some(capture) = rerank_capture {
                    *capture = goal_ranks::capture(records, &ranked[..count]);
                }
                count != 0
            } else {
                false
            }
        }),
        true,
        true,
    )
}

#[cfg(test)]
fn select_with_rankers(
    candidates: Vec<String>,
    query: &str,
    reference_state: &str,
    vector_rank: impl FnOnce(&[String]) -> Vec<usize>,
    rerank: impl FnOnce(&[String], &mut [usize]),
) -> Vec<String> {
    select_with_rankers_policy(
        candidates,
        query,
        reference_state,
        vector_rank,
        |records, ranked| {
            rerank(records, ranked);
            false
        },
        true,
    )
}

#[cfg(test)]
fn select_with_rankers_policy<V: Into<VectorMatches>>(
    candidates: Vec<String>,
    query: &str,
    reference_state: &str,
    vector_rank: impl FnOnce(&[String]) -> V,
    rerank: impl FnOnce(&[String], &mut [usize]) -> bool,
    protect_vector_head: bool,
) -> Vec<String> {
    select_with_rankers_and_diversity(
        candidates,
        query,
        reference_state,
        vector_rank,
        rerank,
        protect_vector_head,
        true,
    )
}

#[cfg(test)]
fn select_with_rankers_and_diversity<V: Into<VectorMatches>>(
    candidates: Vec<String>,
    query: &str,
    reference_state: &str,
    vector_rank: impl FnOnce(&[String]) -> V,
    rerank: impl FnOnce(&[String], &mut [usize]) -> bool,
    protect_vector_head: bool,
    diversify: bool,
) -> Vec<String> {
    select_core(
        candidates,
        query,
        reference_state,
        Some(vector_rank),
        Some(rerank),
        protect_vector_head,
        diversify,
    )
}

fn select_core<V: Into<VectorMatches>>(
    candidates: Vec<String>,
    query: &str,
    reference_state: &str,
    vector_rank: Option<impl FnOnce(&[String]) -> V>,
    rerank: Option<impl FnOnce(&[String], &mut [usize]) -> bool>,
    protect_vector_head: bool,
    diversify: bool,
) -> Vec<String> {
    // Keep the newest exact duplicate, without merging different observations.
    let start_idx = candidates.len().saturating_sub(MEMORY_HISTORY_LIMIT);
    let mut keep = [false; MEMORY_HISTORY_LIMIT];
    let mut kept_count = 0usize;
    {
        let mut seen = crate::fx::FxHashSet::with_capacity_and_hasher(
            candidates.len() - start_idx,
            Default::default(),
        );
        for (offset, text) in candidates[start_idx..].iter().enumerate().rev() {
            if seen.insert(text.as_str()) {
                keep[offset] = true;
                kept_count += 1;
            }
        }
    }
    let mut records = Vec::with_capacity(kept_count);
    for (offset, text) in candidates.into_iter().skip(start_idx).enumerate() {
        if keep[offset] {
            records.push(text);
        }
    }
    // Keep reports searchable even if they are the only history, but reserve
    // mixed prompts for direct evidence rather than letting reports dominate.
    let has_other_sources = records.iter().any(|text| !is_assistant_memory_note(text));
    let report_limit = if has_other_sources {
        MAX_ASSISTANT_NOTES_WITH_EVIDENCE
    } else {
        MAX_RECORDS
    };
    let evidence: Vec<_> = records
        .iter()
        .map(|text| memory_graph::Evidence::parse(text))
        .collect();
    let representatives = memory_graph::ranking_representatives(&evidence);
    let rank_len = representatives.len();
    let needs_slice = vector_rank.is_some() || rerank.is_some();
    let narrowed = (needs_slice && rank_len != records.len()).then(|| {
        representatives
            .iter()
            .map(|&i| records[i].clone())
            .collect::<Vec<_>>()
    });
    let routes = memory_rank::query_routes(query, reference_state);
    let (lexical, clause_anchors) = memory_rank::lexical_by(
        rank_len,
        |i| records[representatives[i]].as_str(),
        &routes.terms,
        routes.clause_count,
    );
    let mut lanes: Vec<_> = lexical
        .into_iter()
        .enumerate()
        .map(|(index, ranking)| (ranking, if index == 0 { 1.0 } else { 0.45 }))
        .collect();
    let VectorMatches {
        primary: vector,
        clauses,
        clause_cluster,
        scouted_head,
    } = match vector_rank {
        Some(f) => f(narrowed.as_deref().unwrap_or(&records)).into(),
        None => VectorMatches::default(),
    };
    let vector_head = (protect_vector_head && vector.len() >= MIN_VECTOR_RANK_FOR_RECENCY_TRADEOFF)
        .then(|| representatives[vector[0]]);
    let pressure = (diversify
        && !vector.is_empty()
        && clauses.is_empty()
        && clause_cluster.is_none()
        && scouted_head.is_none())
    .then(|| {
        prompt_diversity::Pressure::new(
            query,
            vector.iter().map(|&i| {
                let orig = representatives[i];
                (orig, records[orig].as_str())
            }),
        )
    })
    .flatten();
    lanes.push((vector, 1.0));
    let graph_evidence: Vec<_> = representatives
        .iter()
        .map(|&i| evidence[i].as_ref())
        .collect();
    let seeds = memory_rank::fuse(
        rank_len,
        lanes.iter().map(|(lane, w)| (lane.as_slice(), *w)),
    );
    lanes.push((memory_graph::related(&graph_evidence, &seeds), 0.35));
    let mut ranked = memory_rank::fuse(rank_len, lanes);
    let reranked = match rerank {
        Some(f) => f(narrowed.as_deref().unwrap_or(&records), &mut ranked),
        None => false,
    };
    let names = super::memory_entity_rank::anchors(
        graph_evidence
            .iter()
            .map(|row| row.map(memory_graph::Evidence::names)),
        &ranked,
        query,
    );
    let anchors: Vec<_> = clause_anchors
        .into_iter()
        .chain(names)
        .map(|index| representatives[index])
        .collect();
    for index in &mut ranked {
        *index = representatives[*index];
    }
    // Share bytes as well as record slots. Keep the newest fitting record even
    // if it exceeds half the budget; never truncate a record to force it in.
    let recent_bytes = if ranked.is_empty() {
        MAX_BYTES
    } else {
        records
            .iter()
            .rev()
            .find(|text| text.len() <= MAX_BYTES)
            .map_or(MAX_BYTES / 2, |text| text.len().max(MAX_BYTES / 2))
    };
    // Keep distinct recent sightings and ranked evidence ahead of redundant
    // revisions. Repeats remain eligible during fill, and a query with no
    // ranking signal still keeps its recency fallback.
    let has_query = !query.trim().is_empty();
    let favor_distinct = has_query && !ranked.is_empty();
    let mut recent_reports = 0;
    let mut recent_notes = Vec::with_capacity(if has_other_sources {
        MAX_ASSISTANT_NOTES_WITH_EVIDENCE
    } else {
        0
    });
    let recent: Vec<_> = (0..records.len())
        .rev()
        .filter(|&index| {
            if !is_assistant_memory_note(&records[index]) {
                return true;
            }
            if has_other_sources {
                if let Some(note) = extract_assistant_note(&records[index]) {
                    if recent_notes.iter().any(|kept| subsumes_note(kept, &note)) {
                        return false;
                    }
                    if recent_reports < report_limit {
                        recent_notes.push(note);
                    }
                }
            }
            recent_reports += 1;
            recent_reports <= report_limit
        })
        .take(RECENT_RECORDS)
        .collect();
    let priority = recent
        .iter()
        .copied()
        .map(|index| (index, Priority::Recent))
        // A broad clause can have enough lexical/RRF hits to crowd out a
        // different, well-supported clause. At most two existing candidates
        // get early consideration, followed by bounded literal entity anchors.
        .chain(anchors.iter().map(|&i| (i, Priority::RankedDistinct)))
        .chain(
            ranked
                .iter()
                .map(|&index| (index, Priority::RankedDistinct)),
        )
        // A paraphrase (or one of several requested facts) can have no lexical
        // match. Give a few distinct sightings priority over repeats, without
        // assuming they answer the request or displacing ranked unique evidence.
        .chain((0..records.len()).rev().filter_map(|index| {
            (has_query
                && evidence[index]
                    .as_ref()
                    .is_some_and(memory_graph::Evidence::names_entity))
            .then_some((index, Priority::DistinctBackfill))
        }))
        .chain(ranked.iter().map(|&index| (index, Priority::Fill)))
        // Reclaim all unused budget in recency order, including skipped items.
        .chain(
            (0..records.len())
                .rev()
                .map(|index| (index, Priority::Fill)),
        );
    let mut selected = [false; MEMORY_HISTORY_LIMIT];
    let mut selected_len = 0usize;
    let mut selected_evidence: Vec<&memory_graph::Evidence> = Vec::with_capacity(MAX_RECORDS);
    let mut selected_notes = Vec::with_capacity(if has_other_sources {
        MAX_ASSISTANT_NOTES_WITH_EVIDENCE
    } else {
        0
    });
    let mut bytes = 0;
    let mut backfilled = 0;
    let mut recent_entity_repeat = false;
    let mut reports = 0;
    for (index, priority) in priority {
        if selected_len == MAX_RECORDS {
            break;
        }
        let backfill = matches!(priority, Priority::DistinctBackfill);
        let defer_repeat = matches!(
            priority,
            Priority::RankedDistinct | Priority::DistinctBackfill
        );
        let byte_limit = if matches!(priority, Priority::Recent) {
            recent_bytes
        } else {
            MAX_BYTES
        };
        let is_report = is_assistant_memory_note(&records[index]);
        if (is_report && reports == report_limit)
            || (backfill && (!recent_entity_repeat || backfilled == MAX_DISTINCT_BACKFILL))
            || selected[index]
            || bytes + records[index].len() > byte_limit
        {
            continue;
        }
        let pending_note = if has_other_sources && is_report {
            let note = extract_assistant_note(&records[index]);
            if let Some(ref n) = note {
                if selected_notes.iter().any(|kept| subsumes_note(kept, n)) {
                    continue;
                }
            }
            note
        } else {
            None
        };
        if let Some(entry) = evidence.get(index).and_then(Option::as_ref) {
            let repeat = selected_evidence.iter().any(|old| entry.near_repeat(old));
            if defer_repeat && repeat {
                continue;
            }
            if matches!(priority, Priority::Recent) && repeat {
                recent_entity_repeat |= entry.names_entity();
                if favor_distinct && selected_evidence.iter().any(|old| entry.same_sighting(old)) {
                    continue;
                }
            }
            selected_evidence.push(entry);
        }
        if let Some(note) = pending_note {
            selected_notes.push(note);
        }
        reports += usize::from(is_report);
        backfilled += usize::from(backfill);
        bytes += records[index].len();
        selected[index] = true;
        selected_len += 1;
    }
    // Let confident semantic hits recover evidence missed by fusion, without
    // taking a ranked/anchor slot or overriding a successful rerank.
    if has_query
        && !reranked
        && (vector_head.is_some() || !clauses.is_empty() || scouted_head.is_some())
    {
        let cluster = clause_cluster.map(|indices| indices.map(|i| representatives[i]));
        let other_head = match clauses.as_slice() {
            [head] => Some(representatives[*head]),
            _ => None,
        };
        let heads: Vec<_> = vector_head
            .into_iter()
            .chain(clauses.into_iter().map(|index| representatives[index]))
            .chain(scouted_head.map(|index| representatives[index]))
            .collect();
        let extras = heads
            .iter()
            .map(|&head| (head, None))
            .chain(cluster.map(|[first, second, third]| (third, Some([first, second]))));
        for (head, prerequisites) in extras {
            if prerequisites.is_some_and(|[first, second]| {
                !selected[first]
                    || !selected[second]
                    || !other_head.is_some_and(|other| selected[other])
            }) || selected[head]
                || is_assistant_memory_note(&records[head])
                || evidence[head].as_ref().is_some_and(|entry| {
                    (0..records.len())
                        .filter(|&i| selected[i])
                        .filter_map(|i| evidence[i].as_ref())
                        .any(|old| entry.near_repeat(old))
                })
            {
                continue;
            }
            if let Some(&replaced) = recent.iter().skip(RECENT_RECORDS / 2).rev().find(|&&i| {
                selected[i]
                    && !ranked.contains(&i)
                    && !anchors.contains(&i)
                    && !heads.contains(&i)
                    && !prerequisites.is_some_and(|indices| indices.contains(&i))
                    && bytes - records[i].len() + records[head].len() <= MAX_BYTES
            }) {
                bytes = bytes - records[replaced].len() + records[head].len();
                selected[replaced] = false;
                selected[head] = true;
            }
        }
    }
    if let Some(pressure) = pressure.filter(|_| !reranked) {
        let variants = (0..records.len())
            .filter(|&i| selected[i] && pressure.variant(&records[i]))
            .count();
        if variants >= 3 {
            let donor = ranked.iter().rev().copied().find(|&i| {
                selected[i]
                    && !recent.contains(&i)
                    && !anchors.contains(&i)
                    && Some(i) != vector_head
                    && pressure.variant(&records[i])
            });
            if let Some(donor) = donor {
                if let Some(candidate) = pressure.alternatives().find(|&i| {
                    !selected[i]
                        && !is_assistant_memory_note(&records[i])
                        && bytes - records[donor].len() + records[i].len() <= MAX_BYTES
                        && evidence[i].as_ref().is_none_or(|entry| {
                            (0..records.len())
                                .filter(|&j| selected[j])
                                .filter_map(|j| evidence[j].as_ref())
                                .all(|old| !entry.near_repeat(old))
                        })
                }) {
                    selected[donor] = false;
                    selected[candidate] = true;
                }
            }
        }
    }
    records
        .into_iter()
        .enumerate()
        .filter_map(|(index, text)| selected[index].then_some(text))
        .collect()
}

#[cfg(test)]
#[path = "memory_recall_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "memory_compound_tests.rs"]
mod compound_tests;

#[cfg(test)]
#[path = "memory_provenance_tests.rs"]
mod provenance_tests;

#[cfg(test)]
#[path = "memory_recall_pressure_tests.rs"]
mod pressure_tests;

#[cfg(test)]
#[path = "memory_recall_game_tests.rs"]
mod game_tests;

#[cfg(test)]
#[path = "memory_quality_tests.rs"]
mod quality_tests;

#[cfg(test)]
#[path = "memory_semantic_tests.rs"]
mod semantic_tests;

#[cfg(test)]
#[path = "memory_vector_head_tests.rs"]
mod vector_head_tests;
