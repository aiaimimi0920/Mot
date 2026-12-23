//! Test-only adapters for exercising the production selector with controlled rankings.
use super::{select_core, select_ranked, Evidence, Ranking, RemoteRecall, VectorMatches};

pub(in super::super) fn select(candidates: Vec<String>, query: Option<&str>) -> Vec<String> {
    select_hybrid(candidates, query.unwrap_or(""), "", None)
}

pub(in super::super) fn select_hybrid(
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

pub(super) fn select_with_rankers(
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

pub(super) fn select_with_rankers_policy<V: Into<VectorMatches>>(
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

pub(super) fn select_with_rankers_and_diversity<V: Into<VectorMatches>>(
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
