//! Equal-encoding ablation of candidate priority, not an end-to-end clock test.
use super::*;
use crate::provider::memory_remote::{
    clause_head, prioritize_cold_batches, VectorMatches, MIN_CLAUSE_DOCUMENTS,
};

pub(super) fn compare(
    suite: &str,
    orders: &[(&str, Vec<String>)],
    cases: &[(&str, &str, Vec<&str>)],
    queries: &[Vec<f64>],
    embeddings: &HashMap<&str, &Vec<f64>>,
    clause_vectors: Option<&[Option<[Vec<f64>; 2]>]>,
) -> bool {
    let budgets = [12, 24, 36, 48, 60, 72, 84, 96];
    let mut totals = [[[0; 2]; 2]; 8];
    let mut tails = [[[0; 2]; 3]; 8];
    let mut possible = 0;
    for (name, docs) in orders {
        let base: Vec<_> = diverse_first(age_stratified(docs)).collect();
        let mut candidate = base.clone();
        prioritize_cold_batches(&mut candidate);
        for (case, ((id, query, expected), vector)) in cases.iter().zip(queries).enumerate() {
            possible += expected.len();
            let select = |order: &[&str], budget| {
                let sampled: HashSet<_> = order[..budget].iter().copied().collect();
                let output = super::super::super::select_with_rankers_policy(
                    docs.clone(),
                    query,
                    "",
                    |records| {
                        let embedding = |text: &str| {
                            sampled.contains(text).then(|| embeddings[text].as_slice())
                        };
                        let mut primary = rank_unique(vector, records, embedding).unwrap();
                        primary.truncate(partial_top_k(budget));
                        let clauses = clause_vectors
                            .filter(|_| budget >= MIN_CLAUSE_DOCUMENTS)
                            .and_then(|vectors| vectors[case].as_ref())
                            .into_iter()
                            .flatten()
                            .filter_map(|query| clause_head(query, records, embedding))
                            .collect();
                        VectorMatches {
                            primary,
                            clauses,
                            clause_cluster: None,
                            scouted_head: None,
                        }
                    },
                    |_, _| false,
                    true,
                );
                let coverage = expected
                    .iter()
                    .filter(|text| sampled.contains(**text))
                    .count();
                Score::default().add(&output, expected, docs);
                let hits: HashSet<_> = expected
                    .iter()
                    .copied()
                    .filter(|t| output.iter().any(|s| s == t))
                    .collect();
                (coverage, hits)
            };
            for (bi, budget) in budgets.into_iter().enumerate() {
                let mut baseline_hits = HashSet::new();
                for (i, order) in [&base, &candidate].into_iter().enumerate() {
                    let (coverage, hits) = select(order, budget);
                    let totals = &mut totals[bi];
                    let count = &mut totals[i];
                    count[0] += coverage;
                    count[1] += hits.len();
                    if i == 0 {
                        baseline_hits = hits;
                    } else {
                        assert!(
                            baseline_hits.is_subset(&hits),
                            "PRIORITY_LOSS {suite}/{name}/{id} budget={budget} missing={:?}",
                            baseline_hits.difference(&hits)
                        );
                        if (24..96).contains(&budget) {
                            for (ti, extra) in [4, 6, 8].into_iter().enumerate() {
                                let (_, tail_hits) = select(order, budget + extra);
                                let [gain, loss] = &mut tails[bi][ti];
                                *gain += tail_hits.difference(&hits).count();
                                *loss += hits.difference(&tail_hits).count();
                                if budget == 84 {
                                    for target in tail_hits.difference(&hits) {
                                        eprintln!("COLD_PARTIAL_TAIL_GAIN {suite}/{name}/{id} work={budget}+{extra} target={target:?}");
                                    }
                                }
                                for target in hits.difference(&tail_hits) {
                                    eprintln!("COLD_PARTIAL_TAIL_LOSS {suite}/{name}/{id} work={budget}+{extra} target={target:?}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    let mut gained = false;
    for (bi, (budget, [[c0, r0], [c1, r1]])) in budgets.into_iter().zip(totals).enumerate() {
        eprintln!("PRIORITY_TOTAL {suite} work={budget} coverage={c0}->{c1}/{possible} recall={r0}->{r1}/{possible} losses=0");
        gained |= r1 > r0;
        if (24..96).contains(&budget) {
            eprintln!("COLD_PARTIAL_TAIL {suite} work={budget} before={r1}/{possible} gain_loss_4_6_8={:?}", tails[bi]);
        }
        if budget == 84 {
            assert!(tails[bi].iter().all(|&[_, loss]| loss == 0));
        }
    }
    gained
}
