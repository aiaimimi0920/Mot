//! Timed loopback profiles for the final authorized document batch.
use super::*;
use crate::provider::memory_remote::prioritize_cold_batches;

#[test]
#[ignore = "requires a local Ollama Qwen model; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_semantic_cold_tail_profiles_equal_prefix_work() {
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
    let mut order: Vec<_> = diverse_first(age_stratified(&docs)).take(96).collect();
    prioritize_cold_batches(&mut order);
    let documents: Vec<_> = order.into_iter().map(str::to_owned).collect();
    let query = format!("{QUERY_INSTRUCTION}{}", QUERIES[3].1);
    let endpoint = |input: &[String]| {
        let start = Instant::now();
        let rows = embed(&agent, &origin, input);
        assert_eq!(rows.len(), input.len());
        start.elapsed().as_millis()
    };
    endpoint(std::slice::from_ref(&query)); // Start measuring after the model is loaded.
    for pass in 0..4 {
        let query_ms = endpoint(std::slice::from_ref(&query));
        let prefix: Vec<_> = documents[..84].chunks_exact(12).map(endpoint).collect();
        let mut tail = [0; 4];
        for i in 0..4 {
            let size = [4, 6, 8, 12][(i + pass) % 4];
            tail[(i + pass) % 4] = endpoint(&documents[84..84 + size]);
        }
        eprintln!(
            "COLD_TAIL_PROFILE pass={pass} query_ms={query_ms} prefix_ms={prefix:?} tail_4_6_8_12_ms={tail:?}"
        );
    }
}

#[test]
#[ignore = "requires a local Ollama Qwen model; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_semantic_cold_tail_compares_timed_and_fixed_production_recall() {
    compare_archive("COLD_TAIL", MemorySearchConfig::with_fixed_local_batches);
}

#[test]
#[ignore = "requires a local Ollama Qwen model; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_semantic_cold_typed_decode_compares_production_recall() {
    compare_archive("COLD_DECODE", MemorySearchConfig::with_legacy_local_decode);
}

#[test]
#[ignore = "requires a local Ollama Qwen model; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_semantic_cold_frontier_compares_timed_production_recall() {
    compare_archive("COLD_FRONTIER", MemorySearchConfig::without_frontier_probe);
}

fn compare_archive(label: &str, baseline: impl Fn(MemorySearchConfig) -> MemorySearchConfig) {
    let address =
        std::env::var("MOT_EVAL_OLLAMA_ADDRESS").expect("MOT_EVAL_OLLAMA_ADDRESS not set");
    let pool = archive_pool();
    let permuted: Vec<_> = (0..pool.len())
        .map(|i| pool[i * 17 % pool.len()].clone())
        .collect();
    let run = |docs: &[String], query, old| {
        let cfg = MemorySearchConfig::default()
            .with_local_embedding(&address, MODEL)
            .unwrap();
        let cfg = if old { baseline(cfg) } else { cfg };
        let fresh = MemoryRemote::new(cfg);
        let start = Instant::now();
        let attempt = fresh.start("cold-tail", &|| true).unwrap();
        let actual = super::super::super::select_ranked(
            docs.to_vec(),
            query,
            "",
            super::super::super::Ranking::Remote(&attempt, None),
        );
        (
            actual,
            fresh.local_cache_documents(),
            start.elapsed().as_millis(),
        )
    };
    let mut total = [[0; 3]; 2];
    for (order, docs) in [("historical", &pool), ("permuted", &permuted)] {
        for (i, &(id, query, expected)) in
            QUERIES.iter().filter(|row| !row.2.is_empty()).enumerate()
        {
            let target = target_strings(expected);
            let mut cases = [(0, 0, 0); 2];
            for arm in [i % 2, (i + 1) % 2] {
                let (output, covered, ms) = run(docs, query, arm == 0);
                let hits = Score::default().add(&output, &target, docs);
                assert!(covered <= VECTOR_INPUT_LIMIT);
                cases[arm] = (hits, covered, ms);
                total[arm][0] += hits;
                total[arm][1] += target.len();
                total[arm][2] += covered;
            }
            eprintln!(
                "{label}_CASE {order}/{id} baseline={:?} current={:?}",
                cases[0], cases[1]
            );
        }
    }
    eprintln!(
        "{label}_TOTAL baseline={:?} current={:?} (hits, possible, documents)",
        total[0], total[1]
    );
    // Load and batch timings can vary between runs; isolated decode and
    // controlled HTTP tests verify the intended change independently.
    assert!(total.iter().all(|row| row[2] > 0));
}
