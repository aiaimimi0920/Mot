//! Counterfactual first turns over the same real vectors and foreground work.
use super::*;
use crate::provider::memory_remote::{
    clause_head, clause_matches, prioritize_cold_batches, query_pair, VectorMatches,
};

#[path = "memory_coverage_diagnostics.rs"]
mod diagnostics;
#[path = "memory_prompt_diversity_eval.rs"]
mod diversity_eval;
#[path = "memory_idle_preencode_holdout.rs"]
mod holdout;
#[path = "memory_idle_preencode_overlap.rs"]
mod overlap;

type Case<'a> = (&'a str, &'a str, Vec<&'a str>);
const ARMS: [&str; 4] = ["cold", "prefix", "tail", "tail_head"];

#[derive(Default)]
struct Delta {
    hits: usize,
    possible: usize,
    losses: usize,
    other: usize,
    unknown_changes: usize,
}

impl Delta {
    fn record(&mut self, baseline: &[String], chosen: &[String], expected: &[&str]) {
        self.possible += expected.len();
        for &fact in expected {
            let had = baseline.iter().any(|text| text == fact);
            let has = chosen.iter().any(|text| text == fact);
            self.hits += usize::from(has);
            self.losses += usize::from(had && !has);
        }
        self.other += chosen
            .iter()
            .filter(|text| !baseline.contains(text) && !expected.contains(&text.as_str()))
            .count();
        self.unknown_changes += usize::from(expected.is_empty() && baseline != chosen);
    }

    fn record_diversity(&mut self, baseline: &[String], chosen: &[String], expected: &[&str]) {
        let added = chosen
            .iter()
            .filter(|text| !baseline.contains(text))
            .count();
        let removed = baseline
            .iter()
            .filter(|text| !chosen.contains(text))
            .count();
        assert!(added <= 1 && added == removed, "not a single-slot exchange");
        self.record(baseline, chosen, expected);
    }
}

#[test]
#[ignore = "requires a local Ollama Qwen model; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_semantic_idle_preencode_compares_recall_at_equal_foreground_work() {
    let address: std::net::SocketAddrV4 = std::env::var("MOT_EVAL_OLLAMA_ADDRESS")
        .expect("MOT_EVAL_OLLAMA_ADDRESS not set")
        .parse()
        .unwrap();
    assert!(address.ip().is_loopback() && address.port() != 0);
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .try_proxy_from_env(false)
        .build();
    let origin = format!("http://{address}");
    let archive: Vec<_> = QUERIES
        .iter()
        .map(|&(id, text, labels)| (id, text, target_strings(labels)))
        .collect();
    let (observatory, observations) = frontier_eval::observatory();
    let (shipyard, repairs) = holdout::shipyard();
    let (greenhouse, specimens) = diversity_eval::greenhouse();
    for (name, pool, cases) in [
        ("archive", archive_pool(), archive),
        ("observatory", observatory, observations),
        ("shipyard", shipyard, repairs),
        ("greenhouse", greenhouse, specimens),
    ] {
        compare(&agent, &origin, name, &pool, &cases);
    }
}

fn compare(agent: &ureq::Agent, origin: &str, suite: &str, pool: &[String], cases: &[Case<'_>]) {
    let all_vectors: Vec<_> = pool
        .chunks(64)
        .flat_map(|batch| embed(agent, origin, batch))
        .collect();
    let docs: HashMap<_, _> = pool.iter().map(String::as_str).zip(&all_vectors).collect();
    let query_inputs: Vec<_> = cases
        .iter()
        .flat_map(|(_, text, _)| {
            let primary = format!("{QUERY_INSTRUCTION}{text}");
            let [first, second] =
                query_pair(text).unwrap_or_else(|| [primary.clone(), primary.clone()]);
            [primary, first, second]
        })
        .collect();
    let vectors = embed(agent, origin, &query_inputs);
    let mut scattered: Vec<_> = pool.iter().step_by(2).cloned().collect();
    scattered.extend(pool.iter().skip(1).step_by(2).cloned());
    let mut rotated = pool.to_vec();
    rotated.rotate_left(47);
    let orders = [
        ("historical", pool.to_vec()),
        ("interleaved", scattered),
        ("offset", rotated),
        ("reverse", pool.iter().rev().cloned().collect()),
        ("permuted", coprime_order(pool)),
    ];
    for budget in [24, 48, 72] {
        for ahead in [12, 24] {
            let mut totals: [Delta; 4] = std::array::from_fn(|_| Delta::default());
            let mut diversity: [Delta; 4] = std::array::from_fn(|_| Delta::default());
            for (name, records) in &orders {
                let ordinary: Vec<_> = diverse_first(age_stratified(records)).collect();
                let mut cold = ordinary[..VECTOR_INPUT_LIMIT].to_vec();
                prioritize_cold_batches(&mut cold);
                let prefix: HashSet<_> = cold[..ahead].iter().copied().collect();
                let tail: HashSet<_> = cold[VECTOR_INPUT_LIMIT - ahead..].iter().copied().collect();
                let prefix_rows = warm_pool(&prefix, &ordinary, budget);
                let tail_rows = warm_pool(&tail, &ordinary, budget);
                let baseline_rows: HashSet<_> = cold[..budget].iter().copied().collect();
                let extra_rows: HashSet<_> = baseline_rows.union(&tail).copied().collect();
                for ((id, query, expected), rows) in cases.iter().zip(vectors.chunks_exact(3)) {
                    let whole = query_pair(query).is_none();
                    let baseline = choose(records, query, rows, &docs, &baseline_rows, None, false);
                    let scout = whole
                        .then(|| {
                            clause_head(&rows[0], records, |text| {
                                extra_rows.contains(text).then(|| docs[text].as_slice())
                            })
                            .filter(|&i| tail.contains(records[i].as_str()))
                        })
                        .flatten();
                    let arms = [
                        (&baseline_rows, None),
                        (&prefix_rows, None),
                        (&tail_rows, None),
                        (&baseline_rows, scout),
                    ];
                    for (arm, (sampled, head)) in arms.into_iter().enumerate() {
                        let output = if arm == 0 {
                            baseline.clone()
                        } else {
                            choose(records, query, rows, &docs, sampled, head, false)
                        };
                        let revised = choose(records, query, rows, &docs, sampled, head, true);
                        diversity[arm].record_diversity(&output, &revised, expected);
                        totals[arm].record(&baseline, &output, expected);
                        for &fact in expected {
                            let had = baseline.iter().any(|s| s == fact);
                            let has = output.iter().any(|s| s == fact);
                            let kept = revised.iter().any(|s| s == fact);
                            if has != kept {
                                eprintln!("PROMPT_DIVERSITY_CHANGE {suite}/{name}/{id} work={budget}+{ahead} arm={} gain={kept} fact={fact:?}", ARMS[arm]);
                            }
                            if had != has {
                                eprintln!("IDLE_PREENCODE_CHANGE {suite}/{name}/{id} work={budget}+{ahead} arm={} gain={has} fact={fact:?}", ARMS[arm]);
                            }
                            if ahead == 24 && had && !has && matches!(id, &"west" | &"boat") {
                                let added = revised.iter().find(|text| !output.contains(text));
                                eprintln!(
                                    "PROMPT_DIVERSITY_RECOVERY {suite}/{name}/{id} work={budget}+{ahead} arm={} recovered={kept} added={added:?}",
                                    ARMS[arm]
                                );
                                let candidate_rows =
                                    if arm == 1 { &prefix_rows } else { &tail_rows };
                                diagnostics::trace_loss(
                                    &format!("{suite}/{name}/{id}/{budget}+{ahead}/{}", ARMS[arm]),
                                    records,
                                    query,
                                    fact,
                                    &rows[0],
                                    &docs,
                                    [&baseline_rows, candidate_rows],
                                );
                            }
                        }
                    }
                }
            }
            for ((name, d), revised) in ARMS.into_iter().zip(totals).zip(diversity) {
                eprintln!("IDLE_PREENCODE_TOTAL {suite} work={budget}+{ahead} arm={name} hits={}/{} losses={} other={} unknown_changes={}", d.hits, d.possible, d.losses, d.other, d.unknown_changes);
                eprintln!("PROMPT_DIVERSITY_TOTAL {suite} work={budget}+{ahead} arm={name} baseline={} revised={}/{} losses={} other={} unknown_changes={}", d.hits, revised.hits, revised.possible, revised.losses, revised.other, revised.unknown_changes);
                assert_eq!(
                    revised.losses, 0,
                    "{suite} work={budget}+{ahead} arm={name} lost an existing hit"
                );
                if matches!(
                    (suite, budget, ahead, name),
                    ("observatory", 72, 24, "prefix" | "tail")
                        | ("shipyard", 48, 24, "prefix" | "tail")
                ) {
                    assert!(
                        revised.hits > d.hits,
                        "{suite} work={budget}+{ahead} arm={name} did not recover any encoded evidence"
                    );
                }
            }
        }
    }
}

fn warm_pool<'a>(
    cached: &HashSet<&'a str>,
    ordinary: &[&'a str],
    budget: usize,
) -> HashSet<&'a str> {
    cached
        .iter()
        .copied()
        .chain(
            ordinary
                .iter()
                .copied()
                .filter(|text| !cached.contains(text))
                .take(budget),
        )
        .collect()
}

fn coprime_order(pool: &[String]) -> Vec<String> {
    let mut stride = 17;
    loop {
        let next: Vec<_> = (0..pool.len()).map(|i| (i * stride) % pool.len()).collect();
        if next.iter().copied().collect::<HashSet<_>>().len() == pool.len() {
            return next.into_iter().map(|i| pool[i].clone()).collect();
        }
        stride += 1;
    }
}

fn choose(
    records: &[String],
    query: &str,
    query_rows: &[Vec<f64>],
    docs: &HashMap<&str, &Vec<f64>>,
    available: &HashSet<&str>,
    scouted_head: Option<usize>,
    diversify: bool,
) -> Vec<String> {
    let embedding = |text: &str| available.contains(text).then(|| docs[text].as_slice());
    let mut primary = rank_unique(&query_rows[0], records, embedding).unwrap();
    primary.truncate(partial_top_k(available.len()));
    let (clauses, clause_cluster) = if query_pair(query).is_some() {
        clause_matches(&query_rows[1..3], records, embedding)
    } else {
        (Vec::new(), None)
    };
    let chosen = super::super::super::select_with_rankers_and_diversity(
        records.to_vec(),
        query,
        "",
        |_| VectorMatches {
            primary,
            clauses,
            clause_cluster,
            scouted_head,
        },
        |_, _| false,
        true,
        diversify,
    );
    Score::default().add(&chosen, &[], records);
    chosen
}
