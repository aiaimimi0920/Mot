//! Hybrid retrieval over an already-authorized candidate pool, oldest first.
use super::{memory_graph, memory_rank};
use crate::provider::{
    memory_remote::{RemoteRecall, VectorMatches},
    store::{is_assistant_memory_note, MEMORY_HISTORY_LIMIT},
};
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
    select_with_rankers_policy(
        candidates,
        query,
        reference_state,
        |records| {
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
        },
        |records, ranked| {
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
        },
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

fn select_with_rankers_and_diversity<V: Into<VectorMatches>>(
    candidates: Vec<String>,
    query: &str,
    reference_state: &str,
    vector_rank: impl FnOnce(&[String]) -> V,
    rerank: impl FnOnce(&[String], &mut [usize]) -> bool,
    protect_vector_head: bool,
    diversify: bool,
) -> Vec<String> {
    // Keep the newest exact duplicate, without merging different observations.
    let mut seen = HashSet::new();
    let mut records: Vec<_> = candidates
        .into_iter()
        .rev()
        .take(MEMORY_HISTORY_LIMIT)
        .filter(|text| seen.insert(text.clone()))
        .collect();
    records.reverse();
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
    let narrowed = (representatives.len() != records.len()).then(|| {
        representatives
            .iter()
            .map(|&i| records[i].clone())
            .collect::<Vec<_>>()
    });
    let ranking_records = narrowed.as_deref().unwrap_or(&records);
    let routes = memory_rank::query_routes(query, reference_state);
    let (lexical, clause_anchors) =
        memory_rank::lexical(ranking_records, &routes.terms, routes.clause_count);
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
    } = vector_rank(ranking_records).into();
    let vector_head = (protect_vector_head && vector.len() >= MIN_VECTOR_RANK_FOR_RECENCY_TRADEOFF)
        .then(|| representatives[vector[0]]);
    let pressure =
        (diversify && clauses.is_empty() && clause_cluster.is_none() && scouted_head.is_none())
            .then(|| {
                prompt_diversity::Pressure::new(
                    query,
                    vector
                        .iter()
                        .map(|&i| (representatives[i], ranking_records[i].as_str())),
                )
            })
            .flatten();
    lanes.push((vector, 1.0));
    let graph_evidence: Vec<_> = representatives
        .iter()
        .map(|&i| evidence[i].as_ref())
        .collect();
    let seeds = memory_rank::fuse(ranking_records.len(), lanes.iter().cloned());
    lanes.push((memory_graph::related(&graph_evidence, &seeds), 0.35));
    let mut ranked = memory_rank::fuse(ranking_records.len(), lanes);
    let reranked = rerank(ranking_records, &mut ranked);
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
    let recent: Vec<_> = (0..records.len())
        .rev()
        .filter(|&index| {
            if !is_assistant_memory_note(&records[index]) {
                return true;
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
    let mut selected = HashSet::new();
    let mut selected_evidence: Vec<&memory_graph::Evidence> = Vec::new();
    let mut bytes = 0;
    let mut backfilled = 0;
    let mut recent_entity_repeat = false;
    let mut reports = 0;
    for (index, priority) in priority {
        if selected.len() == MAX_RECORDS {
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
            || selected.contains(&index)
            || bytes + records[index].len() > byte_limit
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
        reports += usize::from(is_report);
        backfilled += usize::from(backfill);
        bytes += records[index].len();
        selected.insert(index);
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
                !selected.contains(&first)
                    || !selected.contains(&second)
                    || !other_head.is_some_and(|other| selected.contains(&other))
            }) || selected.contains(&head)
                || is_assistant_memory_note(&records[head])
                || evidence[head].as_ref().is_some_and(|entry| {
                    selected
                        .iter()
                        .filter_map(|&i| evidence[i].as_ref())
                        .any(|old| entry.near_repeat(old))
                })
            {
                continue;
            }
            if let Some(&replaced) = recent.iter().skip(RECENT_RECORDS / 2).rev().find(|i| {
                selected.contains(i)
                    && !ranked.contains(i)
                    && !anchors.contains(i)
                    && !heads.contains(i)
                    && !prerequisites.is_some_and(|indices| indices.contains(i))
                    && bytes - records[**i].len() + records[head].len() <= MAX_BYTES
            }) {
                bytes = bytes - records[replaced].len() + records[head].len();
                selected.remove(&replaced);
                selected.insert(head);
            }
        }
    }
    if let Some(pressure) = pressure.filter(|_| !reranked) {
        let variants = selected
            .iter()
            .filter(|&&i| pressure.variant(&records[i]))
            .count();
        if variants >= 3 {
            let donor = ranked.iter().rev().copied().find(|i| {
                selected.contains(i)
                    && !recent.contains(i)
                    && !anchors.contains(i)
                    && Some(*i) != vector_head
                    && pressure.variant(&records[*i])
            });
            if let Some(donor) = donor {
                if let Some(candidate) = pressure.alternatives().find(|&i| {
                    !selected.contains(&i)
                        && !is_assistant_memory_note(&records[i])
                        && bytes - records[donor].len() + records[i].len() <= MAX_BYTES
                        && evidence[i].as_ref().is_none_or(|entry| {
                            selected
                                .iter()
                                .filter_map(|&j| evidence[j].as_ref())
                                .all(|old| !entry.near_repeat(old))
                        })
                }) {
                    selected.remove(&donor);
                    selected.insert(candidate);
                }
            }
        }
    }
    records
        .into_iter()
        .enumerate()
        .filter_map(|(index, text)| selected.contains(&index).then_some(text))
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
