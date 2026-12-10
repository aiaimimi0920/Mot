//! Compares request grouping at the same document order and work.
use super::*;
use crate::provider::memory_remote::{cosine_ranking, prioritize_cold_batches};

#[test]
#[ignore = "requires a local Ollama Qwen model; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_semantic_cold_batch_profiles_different_request_grouping() {
    let address: std::net::SocketAddrV4 = std::env::var("MOT_EVAL_OLLAMA_ADDRESS")
        .expect("MOT_EVAL_OLLAMA_ADDRESS not set")
        .parse()
        .unwrap();
    assert!(address.ip().is_loopback() && address.port() != 0);
    let origin = format!("http://{address}");
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .try_proxy_from_env(false)
        .build();
    let pool = archive_pool();
    let docs: Vec<_> = (0..pool.len())
        .map(|i| pool[i * 17 % pool.len()].clone())
        .collect();
    let mut order: Vec<_> = diverse_first(age_stratified(&docs))
        .take(VECTOR_INPUT_LIMIT)
        .collect();
    prioritize_cold_batches(&mut order);
    let query = format!("{QUERY_INSTRUCTION}{}", QUERIES[4].1);
    let mut input = vec![query];
    input.extend(order.into_iter().take(48).map(str::to_owned));
    embed(&agent, &origin, &input[..1]);

    let plans: [(&str, &[usize]); 4] = [
        ("12", &[1, 12, 12, 12, 12]),
        ("join-first-12", &[13, 12, 12, 12]),
        ("24", &[1, 24, 24]),
        ("join-first-24", &[25, 24]),
    ];
    let mut timings: [Vec<_>; 4] = Default::default();
    let mut reference = None;
    for pass in 0..8 {
        for i in 0..plans.len() {
            let arm = (i + pass) % plans.len();
            let (name, plan) = plans[arm];
            let start = Instant::now();
            let mut rows = Vec::new();
            for &size in plan {
                rows.extend(embed(
                    &agent,
                    &origin,
                    &input[rows.len()..rows.len() + size],
                ));
            }
            let elapsed = start.elapsed().as_millis();
            assert_eq!(rows.len(), input.len());
            let ranked = cosine_ranking(&rows[0], &rows[1..]).unwrap();
            let reference = reference.get_or_insert_with(|| ranked.clone());
            let shared = ranked[..16]
                .iter()
                .filter(|i| reference[..16].contains(i))
                .count();
            eprintln!("LOCAL_BATCH_GROUPING pass={pass} plan={name} elapsed_ms={elapsed} shared_top16={shared}/16");
            timings[arm].push(elapsed);
        }
    }
    for ((name, _), samples) in plans.into_iter().zip(&mut timings) {
        samples.sort_unstable();
        eprintln!(
            "LOCAL_BATCH_GROUPING_TOTAL plan={name} median_ms={} range={}–{}",
            (samples[3] + samples[4]) / 2,
            samples[0],
            samples[7],
        );
    }
}
