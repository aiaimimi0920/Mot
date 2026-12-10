//! Plain-text diagnostics: distinguish vector coverage, lexical fusion and slots.
use super::*;
use crate::provider::session::memory_rank;

pub(super) fn trace_loss(
    label: &str,
    records: &[String],
    query: &str,
    target: &str,
    vector: &[f64],
    docs: &HashMap<&str, &Vec<f64>>,
    pools: [&HashSet<&str>; 2],
) {
    let target_index = records.iter().position(|text| text == target).unwrap();
    assert!(records
        .iter()
        .all(|record| super::super::super::super::memory_graph::Evidence::parse(record).is_none()));
    let position = |rank: &[usize]| rank.iter().position(|&i| i == target_index).map(|i| i + 1);
    let routes = memory_rank::query_routes(query, "");
    let (lexical, anchors) = memory_rank::lexical(records, &routes.terms, routes.clause_count);
    let lexical_positions: Vec<_> = lexical.iter().map(|rank| position(rank)).collect();
    let similarity = |index: usize| {
        docs[records[index].as_str()]
            .iter()
            .zip(vector)
            .map(|(a, b)| a * b)
            .sum::<f64>()
    };
    for (state, pool) in ["baseline", "expanded"].into_iter().zip(pools) {
        let ranked = rank_unique(vector, records, |text| {
            pool.contains(text).then(|| docs[text].as_slice())
        })
        .unwrap();
        let retained = &ranked[..ranked.len().min(partial_top_k(pool.len()))];
        let fused = memory_rank::fuse(
            records.len(),
            lexical
                .iter()
                .cloned()
                .enumerate()
                .map(|(i, rank)| (rank, if i == 0 { 1.0 } else { 0.45 }))
                .chain([(retained.to_vec(), 1.0)]),
        );
        let leaders: Vec<_> = ranked
            .iter()
            .take(3)
            .map(|&i| (format!("{:.3}", similarity(i)), &records[i]))
            .collect();
        eprintln!(
            "COVERAGE_LOSS {label} state={state} sampled={} vector={:?}/{:?} cosine={:.3} lex={lexical_positions:?} anchors={anchors:?} fused={:?} leaders={leaders:?}",
            pool.len(), position(&ranked), position(retained), similarity(target_index), position(&fused),
        );
    }
}
