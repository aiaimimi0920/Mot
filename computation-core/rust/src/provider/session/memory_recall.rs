//! Hybrid retrieval over an already-authorized candidate pool, oldest first.
use super::{
    memory_entity_rank::{self, NameQuery},
    memory_graph::{self, Evidence},
    memory_rank,
};
use crate::provider::{
    memory_remote::{RemoteRecall, VectorMatches},
    store::{is_assistant_memory_note, MEMORY_HISTORY_LIMIT},
};
#[cfg(test)]
use std::collections::HashSet;

#[path = "memory_goal_ranks.rs"]
mod goal_ranks;
#[path = "memory_note_budget.rs"]
mod note_budget;
#[path = "memory_prompt_diversity.rs"]
mod prompt_diversity;
#[path = "memory_single_lookup.rs"]
mod single_lookup;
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
    let rankers = remote.map(|remote| {
        let vector = move |records: &[String], evidence: &[Option<&Evidence>]| {
            let vectors = if records.len() > RECENT_RECORDS {
                remote.vector_matches(query, records)
            } else {
                VectorMatches::default()
            };
            if let Some((primary, clauses, cluster, scout)) = vector_capture {
                let key = |i: usize| goal_ranks::capture_key(&records[i], evidence[i]);
                *primary = vectors.primary.iter().copied().map(key).collect();
                *clauses = vectors.clauses.iter().copied().map(key).collect();
                *cluster = vectors.clause_cluster.map(|indices| indices.map(key));
                *scout = vectors.scouted_head.map(key);
            }
            vectors
        };
        let rerank =
            move |records: &[String], evidence: &[Option<&Evidence>], ranked: &mut [usize]| {
                let count = if records.len() > RECENT_RECORDS {
                    remote.rerank(query, records, ranked)
                } else {
                    0
                };
                if let Some(capture) = rerank_capture {
                    *capture = ranked[..count]
                        .iter()
                        .map(|&i| goal_ranks::capture_key(&records[i], evidence[i]))
                        .collect();
                }
                count != 0
            };
        (vector, rerank)
    });
    select_core(
        candidates,
        query,
        reference_state,
        previous,
        rankers,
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
        None,
        Some((
            |rows: &[String], _: &[Option<&Evidence>]| vector_rank(rows),
            |rows: &[String], _: &[Option<&Evidence>], ranking: &mut [usize]| rerank(rows, ranking),
        )),
        protect_vector_head,
        diversify,
    )
}

fn select_core<V: Into<VectorMatches>>(
    candidates: Vec<String>,
    query: &str,
    reference_state: &str,
    previous: Option<&GoalRanks>,
    rankers: Option<(
        impl FnOnce(&[String], &[Option<&Evidence>]) -> V,
        impl FnOnce(&[String], &[Option<&Evidence>], &mut [usize]) -> bool,
    )>,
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
    let name_query = NameQuery::new(query);
    let (evidence, pair_latest) = single_lookup::parse_evidence(&mut records, query, &name_query);
    let representatives = memory_graph::ranking_representatives(&evidence);
    let rank_len = representatives.len();
    let graph_evidence: Vec<_> = representatives
        .iter()
        .map(|&i| evidence[i].as_ref())
        .collect();
    // Only a live ranker needs a contiguous text slice. Continuations can
    // use the same representative indices and parsed evidence as the graph.
    let narrowed = (rankers.is_some() && rank_len != records.len()).then(|| {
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
    let rank_texts = narrowed.as_deref().unwrap_or(&records);
    let (vectors, order, rerank) = if let Some((vector, rerank)) = rankers {
        (
            vector(rank_texts, &graph_evidence).into(),
            Vec::new(),
            Some(rerank),
        )
    } else if let Some(previous) = previous {
        let (vectors, order) = previous.replay(
            representatives
                .iter()
                .map(|&i| (records[i].as_str(), evidence[i].as_ref())),
        );
        (vectors, order, None)
    } else {
        (VectorMatches::default(), Vec::new(), None)
    };
    let VectorMatches {
        primary: vector,
        clauses,
        clause_cluster,
        scouted_head,
    } = vectors;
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
    let mut ranked = memory_rank::fuse(
        rank_len,
        lanes.iter().map(|(lane, w)| (lane.as_slice(), *w)),
    );
    let related = memory_graph::related(&graph_evidence, &ranked);
    if !related.is_empty() {
        lanes.push((related, 0.35));
        ranked = memory_rank::fuse(rank_len, lanes);
    }
    let reranked = match rerank {
        Some(f) => f(rank_texts, &graph_evidence, &mut ranked),
        None => goal_ranks::apply_order(order, &mut ranked),
    };
    let names = memory_entity_rank::anchors(
        graph_evidence
            .iter()
            .map(|row| row.map(memory_graph::Evidence::names)),
        &ranked,
        &name_query,
    );
    // A busy object must not crowd out the other side of an explicit pair.
    // Each validated observation fits in 2 KiB; reserve both before recency.
    let anchors: Vec<_> = pair_latest
        .into_iter()
        .flatten()
        .chain(
            clause_anchors
                .into_iter()
                .chain(names)
                .map(|index| representatives[index]),
        )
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
    let mixed = records.iter().any(|text| !is_assistant_memory_note(text));
    let mut recent_notes = note_budget::NoteBudget::new(mixed);
    let recent: Vec<_> = (0..records.len())
        .rev()
        .filter(|&index| recent_notes.admit(index, &records[index]))
        .take(RECENT_RECORDS)
        .collect();
    let priority = pair_latest
        .into_iter()
        .flatten()
        .map(|index| (index, Priority::Fill))
        .chain(
            recent
                .iter()
                .copied()
                .map(|index| (index, Priority::Recent)),
        )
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
    let mut selected_notes = note_budget::NoteBudget::new(mixed);
    let mut bytes = 0;
    let mut backfilled = 0;
    let mut recent_entity_repeat = false;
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
        if (backfill && (!recent_entity_repeat || backfilled == MAX_DISTINCT_BACKFILL))
            || selected[index]
            || bytes + records[index].len() > byte_limit
            || !selected_notes.admit(index, &records[index])
        {
            continue;
        }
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
