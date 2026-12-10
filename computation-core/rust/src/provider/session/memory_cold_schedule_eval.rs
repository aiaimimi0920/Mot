//! Equal-work comparison: reuse the same real vectors and authorize before
//! sampling, so wall time and model warm-up do not affect variant scores.
use super::super::super::select_with_rankers_policy;
use super::*;
use std::collections::VecDeque;

const VARIANTS: [&str; 7] = [
    "diverse8",
    "diverse12",
    "diverse16",
    "spread8",
    "spread12",
    "adaptive",
    "protect-head",
];
const BUDGETS: [usize; 8] = [12, 24, 36, 48, 60, 72, 84, 96];
const BASELINE: usize = 0;
const ADAPTIVE: usize = VARIANTS.len() - 2;
const PROTECTED: usize = VARIANTS.len() - 1;

fn spread_first<'a>(docs: &'a [String], base: &[&'a str]) -> Vec<&'a str> {
    let mut spread = VecDeque::from([(0, docs.len())]);
    let middle_out = std::iter::from_fn(|| {
        let (lo, hi) = spread.pop_front()?;
        let mid = lo + (hi - lo) / 2;
        if lo < mid {
            spread.push_back((lo, mid));
        }
        if mid + 1 < hi {
            spread.push_back((mid + 1, hi));
        }
        Some(docs[mid].as_str())
    });
    let middle: Vec<_> = middle_out.collect();
    let mut used = HashSet::new();
    let mut out: Vec<_> = base
        .chunks(2)
        .zip(&middle)
        .flat_map(|(base, &middle)| base.iter().copied().chain([middle]))
        .chain(middle.iter().copied())
        .filter(|text| used.insert(*text))
        .collect();
    out.extend(base.iter().copied().filter(|text| used.insert(*text)));
    assert_eq!(out.len(), docs.len());
    out
}

pub(super) fn compare(
    suite: &str,
    orders: &[(&str, Vec<String>)],
    questions: &[(&str, &str, Vec<&str>)],
    query_vectors: &[Vec<f64>],
    embeddings: &HashMap<&str, &Vec<f64>>,
) -> [bool; 2] {
    priority_eval::compare(suite, orders, questions, query_vectors, embeddings, None);
    let mut total = [[0; VARIANTS.len()]; BUDGETS.len()];
    let mut losses = [[0; VARIANTS.len()]; BUDGETS.len()];
    let mut misses = [[0; 3]; BUDGETS.len()];
    let mut protection_losses = [0; BUDGETS.len()];
    let mut possible = 0;
    for (name, docs) in orders {
        let current: Vec<_> = diverse_first(age_stratified(docs)).collect();
        let spread = spread_first(docs, &current);
        for (bi, budget) in BUDGETS.into_iter().enumerate() {
            let mut local = [0; VARIANTS.len()];
            let mut local_losses: [Vec<&str>; VARIANTS.len()] = Default::default();
            for ((id, query, expected), query_vector) in questions.iter().zip(query_vectors) {
                if bi == 0 {
                    possible += expected.len();
                }
                let mut hits = [0; VARIANTS.len()];
                let mut adaptive_targets = Vec::new();
                for (i, (order, cutoff)) in [
                    (&current, PARTIAL_TOP_K),
                    (&current, 12),
                    (&current, 16),
                    (&spread, PARTIAL_TOP_K),
                    (&spread, 12),
                    (&current, partial_top_k(budget)),
                    (&current, partial_top_k(budget)),
                ]
                .into_iter()
                .enumerate()
                {
                    let sampled: HashSet<_> = order[..budget].iter().copied().collect();
                    let mut offered = HashMap::new();
                    let mut fused = HashMap::new();
                    let output = select_with_rankers_policy(
                        docs.clone(),
                        query,
                        "",
                        |records| {
                            let mut rank = rank_unique(query_vector, records, |text| {
                                sampled.contains(text).then(|| embeddings[text].as_slice())
                            })
                            .unwrap();
                            rank.truncate(cutoff);
                            if i == ADAPTIVE {
                                offered.extend(rank.iter().enumerate().map(
                                    |(position, &index)| (records[index].clone(), position + 1),
                                ));
                            }
                            rank
                        },
                        |records, rank| {
                            if i == ADAPTIVE && budget == 96 {
                                fused.extend(rank.iter().enumerate().map(|(position, &index)| {
                                    (records[index].clone(), position + 1)
                                }));
                            }
                            false
                        },
                        i == PROTECTED,
                    );
                    hits[i] = Score::default().add(&output, expected, docs);
                    local[i] += hits[i];
                    if hits[i] < hits[BASELINE] {
                        local_losses[i].push(id);
                    }
                    if i == ADAPTIVE {
                        for &target in expected {
                            if output.iter().any(|text| text == target) {
                                adaptive_targets.push(target);
                            } else {
                                let stage = if !sampled.contains(target) {
                                    0
                                } else if !offered.contains_key(target) {
                                    1
                                } else {
                                    2
                                };
                                misses[bi][stage] += 1;
                                if budget == 96 {
                                    eprintln!(
                                        "COLD_POLICY_MISS {suite}/{name}/{id} work={budget} target={target:?} vector={:?} fused={:?} slots={} bytes={}",
                                        offered.get(target),
                                        fused.get(target),
                                        output.len(),
                                        output.iter().map(String::len).sum::<usize>()
                                    );
                                }
                            }
                        }
                    }
                    if i == PROTECTED {
                        if budget >= 84 {
                            for target in expected {
                                let position =
                                    order.iter().position(|text| text == target).unwrap();
                                if position >= 84 || !output.iter().any(|text| text == target) {
                                    eprintln!(
                                        "COLD_POLICY_TAIL {suite}/{name}/{id} work={budget} queue={} selected={} target={target:?}",
                                        position + 1,
                                        output.iter().any(|text| text == target)
                                    );
                                }
                            }
                        }
                        for target in &adaptive_targets {
                            if !output.iter().any(|text| text == target) {
                                protection_losses[bi] += 1;
                                eprintln!(
                                    "COLD_POLICY_PROTECT_LOSS {suite}/{name}/{id} work={budget} target={target:?}"
                                );
                            }
                        }
                    }
                }
            }
            for (i, variant) in VARIANTS.into_iter().enumerate() {
                total[bi][i] += local[i];
                losses[bi][i] += local_losses[i].len();
                eprintln!(
                    "COLD_POLICY_CASE {suite}/{name} work={budget} {variant} hits={} losses={:?}",
                    local[i], local_losses[i]
                );
            }
        }
    }
    for (bi, budget) in BUDGETS.into_iter().enumerate() {
        for (i, variant) in VARIANTS.into_iter().enumerate() {
            eprintln!(
                "COLD_POLICY_TOTAL {suite} work={budget} {variant} hits={}/{possible} losses={}",
                total[bi][i], losses[bi][i]
            );
        }
        let [unsampled, unranked, unselected] = misses[bi];
        eprintln!(
            "COLD_POLICY_MISSES {suite} work={budget} unsampled={unsampled} unranked={unranked} unselected={unselected}"
        );
        assert_eq!(
            unsampled + unranked + unselected,
            possible - total[bi][ADAPTIVE]
        );
        assert_eq!(
            losses[bi][ADAPTIVE], 0,
            "the adaptive width should not lose a case"
        );
        assert!(total[bi][ADAPTIVE] >= total[bi][BASELINE]);
        eprintln!(
            "COLD_POLICY_PROTECT {suite} work={budget} old={}/{possible} new={}/{possible} losses={}",
            total[bi][ADAPTIVE], total[bi][PROTECTED], protection_losses[bi]
        );
        assert_eq!(protection_losses[bi], 0, "{suite}: lost an existing fact");
    }
    [
        total.iter().any(|hits| hits[ADAPTIVE] > hits[BASELINE]),
        total.iter().any(|hits| hits[PROTECTED] > hits[ADAPTIVE]),
    ]
}
