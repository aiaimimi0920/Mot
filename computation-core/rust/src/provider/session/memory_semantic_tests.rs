use super::super::reaction_tests::fixture;
use super::super::*;
use super::{select_hybrid, select_with_rankers, MAX_BYTES, MAX_RECORDS};
use crate::provider::memory_remote::{cosine_ranking, unit_vector, QUERY_INSTRUCTION};
use std::{io::Read, net::TcpListener};

#[path = "memory_semantic_archive_tests.rs"]
mod archive;
#[path = "memory_semantic_cases.rs"]
mod corpus;

const MODEL: &str = "qwen3-embedding:0.6b";
const FORBIDDEN: &str = "东门警卫巡逻暗号是赤色海藻，只在未授权的房间。";

fn candidate_pool(extra: &[String]) -> Vec<String> {
    let a = TcpListener::bind("127.0.0.1:0").unwrap();
    let (provider, session) = fixture(&a);
    let ns = session.lock().unwrap().namespace.clone();
    for (epoch, tag, text) in std::iter::once((1, "hidden", FORBIDDEN)).chain(
        corpus::CLUES
            .iter()
            .map(|&(_, text)| text)
            .chain(corpus::DISTRACTORS.iter().copied())
            .chain(extra.iter().map(String::as_str))
            .map(|text| (2, "", text)),
    ) {
        provider
            .store
            .append_memory_for_epoch_and_timeline(&ns, "t", "p", "s", epoch, tag, "note", text)
            .unwrap();
    }
    let pool = provider
        .store
        .recall_for_epoch_and_timelines(&ns, 2, &[], MEMORY_HISTORY_LIMIT);
    assert_eq!(
        pool.len(),
        corpus::CLUES.len() + corpus::DISTRACTORS.len() + extra.len()
    );
    assert!(!pool.iter().any(|text| text.contains(FORBIDDEN)));
    pool
}

pub(super) fn embed(agent: &ureq::Agent, origin: &str, input: &[String]) -> Vec<Vec<f64>> {
    let start = Instant::now();
    let data = json!({
        "model": MODEL, "input": input, "truncate": false, "keep_alive": "10m",
    });
    let response = agent
        .post(&format!("{origin}/api/embed"))
        .set("Content-Type", "application/json")
        .timeout(Duration::from_secs(90))
        .send_string(&data.to_string())
        .expect("local Ollama embedding request failed");
    let mut body = Vec::new();
    response
        .into_reader()
        .take(6 * 1024 * 1024)
        .read_to_end(&mut body)
        .unwrap();
    let value: Value = serde_json::from_slice(&body).unwrap();
    let rows = value["embeddings"]
        .as_array()
        .expect("missing model embeddings");
    assert_eq!(rows.len(), input.len());
    let normalized: Vec<_> = rows
        .iter()
        .map(|row| unit_vector(row).expect("invalid model vector"))
        .collect();
    eprintln!(
        "SEMANTIC_EMBED batch={} dim={} elapsed_ms={} server_ms={}",
        input.len(),
        normalized.first().map_or(0, Vec::len),
        start.elapsed().as_millis(),
        value["total_duration"].as_u64().unwrap_or_default() / 1_000_000
    );
    normalized
}

fn target_strings(ids: &[&str]) -> Vec<&'static str> {
    ids.iter()
        .map(|id| {
            corpus::CLUES
                .iter()
                .find(|(candidate, _)| candidate == id)
                .unwrap()
                .1
        })
        .collect()
}

#[derive(Default)]
struct Score {
    hits: usize,
    total: usize,
    zero_hit: usize,
    bytes: usize,
}

impl Score {
    fn add(&mut self, chosen: &[String], target: &[&str], pool: &[String]) -> usize {
        let hits = target
            .iter()
            .filter(|&&e| chosen.iter().any(|s| s == e))
            .count();
        let bytes = chosen.iter().map(String::len).sum::<usize>();
        assert!(bytes <= MAX_BYTES && chosen.len() <= MAX_RECORDS);
        assert!(chosen.iter().all(|text| pool.contains(text)));
        assert!(!chosen.iter().any(|text| text.contains(FORBIDDEN)));
        self.bytes += bytes;
        self.hits += hits;
        self.total += target.len();
        self.zero_hit += usize::from(!target.is_empty() && hits == 0);
        hits
    }
}

#[test]
#[ignore = "requires a local Ollama Qwen model; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_semantic_holdout_compares_a_real_local_embedding_model() {
    let endpoint: std::net::SocketAddrV4 = std::env::var("MOT_EVAL_OLLAMA_ADDRESS")
        .expect("MOT_EVAL_OLLAMA_ADDRESS not set")
        .parse()
        .expect("expected an IPv4 socket address");
    assert!(endpoint.ip().is_loopback() && endpoint.port() != 0);
    let origin = format!("http://{endpoint}");
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .try_proxy_from_env(false)
        .build();
    let pool = candidate_pool(&[]);
    let queries: Vec<_> = corpus::CASES
        .iter()
        .map(|(_, query, _)| format!("{QUERY_INSTRUCTION}{query}"))
        .collect();
    let docs = embed(&agent, &origin, &pool);
    let query_vectors = embed(&agent, &origin, &queries);
    // Measure the warm single-query + full document batch separately from
    // the paired quality ablation, whose document vectors are reused.
    let start = Instant::now();
    embed(&agent, &origin, &queries[..1]);
    embed(&agent, &origin, &pool);
    eprintln!(
        "SEMANTIC_UNCACHED_WARM_PAIR elapsed_ms={}",
        start.elapsed().as_millis()
    );

    let (mut baseline, mut augmented) = (Score::default(), Score::default());
    let (mut wins, mut regressions) = (0, 0);
    for ((id, query, target), encoded) in corpus::CASES.iter().zip(&query_vectors) {
        let target = target_strings(target);
        let local = select_hybrid(pool.clone(), query, "", None);
        let hybrid = select_with_rankers(
            pool.clone(),
            query,
            "",
            |records| {
                assert_eq!(records, pool);
                cosine_ranking(encoded, &docs).unwrap()
            },
            |_, _| {},
        );
        let a = baseline.add(&local, &target, &pool);
        let b = augmented.add(&hybrid, &target, &pool);
        wins += usize::from(b > a);
        regressions += usize::from(b < a);
        eprintln!(
            "SEMANTIC_CASE {id} local={a}/{} vector={b}/{}",
            target.len(),
            target.len()
        );
    }
    for (name, score) in [("local", &baseline), ("vector_rrf", &augmented)] {
        eprintln!(
            "SEMANTIC_TOTAL {name} recall={}/{} zero={} bytes={} forbidden=0",
            score.hits, score.total, score.zero_hit, score.bytes
        );
    }
    eprintln!("SEMANTIC_PAIRED improved={wins} regressed={regressions}");
    assert!(
        augmented.hits > baseline.hits,
        "real vector lane provided no net recall gain"
    );
    assert_eq!(regressions, 0, "a held-out query lost evidence");

    // A cold document cache can take several requests under the production deadline.
    let remote = MemoryRemote::new(
        MemorySearchConfig::default()
            .with_local_embedding(&endpoint.to_string(), MODEL)
            .unwrap(),
    );
    let first_query = corpus::CASES[0].1;
    assert!(
        (0..8).any(|_| {
            let start = Instant::now();
            let attempt = remote.start("semantic-holdout", &|| true).unwrap();
            let ranked = attempt.vector_rank(first_query, &pool);
            eprintln!(
                "SEMANTIC_PRODUCTION_WARMUP rank={} elapsed_ms={}",
                ranked.len(),
                start.elapsed().as_millis()
            );
            !ranked.is_empty()
        }),
        "production vector cache did not converge"
    );
    let mut production = Score::default();
    for (id, query, target) in corpus::CASES {
        let start = Instant::now();
        let attempt = remote.start("semantic-holdout", &|| true).unwrap();
        let selected = select_hybrid(pool.clone(), query, "", Some(&attempt));
        let target = target_strings(target);
        let hits = production.add(&selected, &target, &pool);
        eprintln!(
            "SEMANTIC_PRODUCTION_CASE {id} hit={hits}/{} elapsed_ms={}",
            target.len(),
            start.elapsed().as_millis()
        );
        assert_eq!(hits, target.len(), "{id} in production");
    }
}
