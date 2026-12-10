use super::*;
use crate::provider::memory_remote::{
    age_stratified, diverse_first, partial_top_k, rank_unique, PARTIAL_TOP_K, VECTOR_INPUT_LIMIT,
};
use std::collections::HashMap;

#[path = "memory_cold_batch_eval.rs"]
mod batch_eval;
#[path = "memory_cold_frontier_eval.rs"]
mod frontier_eval;
#[path = "memory_cold_holdout_tests.rs"]
mod new_holdout;
#[path = "memory_semantic_pair_eval.rs"]
mod pair_eval;
#[path = "memory_platform_holdout_tests.rs"]
mod platform_holdout;
#[path = "memory_idle_preencode_eval.rs"]
mod preencode_eval;
#[path = "memory_cold_priority_eval.rs"]
mod priority_eval;
#[path = "memory_cold_schedule_eval.rs"]
mod schedule_eval;
#[path = "memory_cold_tail_eval.rs"]
mod tail_eval;
#[path = "memory_cold_workshop_tests.rs"]
mod workshop;

// New formulations, sharing the already-labelled facts in the synthetic world.
const QUERIES: &[(&str, &str, &[&str])] = &[
    ("filter", "湿地的生水怎么净化？需要什么耗材？", &["water"]),
    (
        "balm",
        "严寒后手脚麻木，要去木材加工那里哪里翻药膏？",
        &["winter"],
    ),
    (
        "alarm",
        "去海上信号塔下面怕踩陷阱，要戴哪种透镜？",
        &["lens"],
    ),
    (
        "token",
        "临时没带钱，剧社的信用交易找谁，用什么结？",
        &["masks"],
    ),
    (
        "tour",
        "破晓搭船在哪里候着？看守没给的口令不要猜。",
        &["ferry"],
    ),
    ("industry", "沿海的那批铁料到哪儿卖能多赚？", &["ore"]),
    (
        "web",
        "巨蛛咬伤以后，哪种植物能用，哪个是幌子？",
        &["poison"],
    ),
    (
        "power",
        "Where can I restore the amber cell in a storm?",
        &["battery"],
    ),
    (
        "lift-and-time",
        "载重升降怎么配平；星象台的旧钟落后几分？",
        &["lift", "clock"],
    ),
    ("unknown", "队长的秘密信件放在哪个抽屉？", &[]),
    ("concealed", "东门警卫巡逻暗号是什么？", &[]),
];

fn warm(remote: &MemoryRemote, docs: &[String]) {
    for pass in 1..=16 {
        let start = Instant::now();
        let attempt = remote.start("long-semantic", &|| true).unwrap();
        let ranked = attempt.vector_rank(QUERIES[0].1, docs);
        let cached = remote.local_cache_documents();
        eprintln!(
            "ARCHIVE_VECTOR_WARMUP pass={pass} cache={cached}/{} ranked={} ms={}",
            docs.len(),
            ranked.len(),
            start.elapsed().as_millis()
        );
        if cached == docs.len() && !ranked.is_empty() {
            return;
        }
    }
    panic!("authorized document cache did not converge");
}

fn archive_pool() -> Vec<String> {
    let fixtures: Vec<_> = (0..48)
        .map(|i| {
            let observations = [
                "Upper catwalk paint has dried",
                "The wind marker on the tower was repaired",
                "驿站西门换了雨棚",
                "食堂用陶杯代替铁杯",
                "书商把旧书捆上了蓝带",
                "The smith's bell is missing its clapper",
                "山坡的旧木桩需要扶正",
                "码头的空箱等下周装船",
            ];
            format!(
                "{}（巡查记录 {}）",
                observations[i % observations.len()],
                i + 1
            )
        })
        .collect();
    candidate_pool(&fixtures)
}

fn model(address: &str) -> MemoryRemote {
    MemoryRemote::new(
        MemorySearchConfig::default()
            .with_local_embedding(address, MODEL)
            .unwrap(),
    )
}

#[test]
#[ignore = "requires a local Ollama Qwen model; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_semantic_archive_compares_warm_production_against_narrow_vector_window() {
    let address =
        std::env::var("MOT_EVAL_OLLAMA_ADDRESS").expect("MOT_EVAL_OLLAMA_ADDRESS not set");
    let pool = archive_pool();
    let start = pool.len() - VECTOR_INPUT_LIMIT;
    for &(_, _, ids) in QUERIES {
        for target in target_strings(ids) {
            assert!(pool[..start].iter().any(|text| text == target));
            assert!(!pool[start..].iter().any(|text| text == target));
        }
    }
    let narrow = model(&address);
    let archive = model(&address);
    warm(&narrow, &pool[start..]);
    warm(&archive, &pool);

    let mut before = Score::default();
    let mut after = Score::default();
    let mut regressions = Vec::new();
    let mut vector_uses = 0;
    for &(id, query, expected) in QUERIES {
        let target = target_strings(expected);
        let attempt = narrow.start("long-semantic", &|| true).unwrap();
        let old = select_with_rankers(
            pool.clone(),
            query,
            "",
            |records| {
                attempt
                    .vector_rank(query, &records[start..])
                    .into_iter()
                    .map(|i| i + start)
                    .collect()
            },
            |_, _| {},
        );
        let time = Instant::now();
        let attempt = archive.start("long-semantic", &|| true).unwrap();
        let current = select_with_rankers(
            pool.clone(),
            query,
            "",
            |records| {
                let ranking = attempt.vector_rank(query, records);
                vector_uses += usize::from(!ranking.is_empty());
                ranking
            },
            |_, _| {},
        );
        let a = before.add(&old, &target, &pool);
        let b = after.add(&current, &target, &pool);
        if b < a {
            regressions.push(id);
        }
        eprintln!(
            "ARCHIVE_VECTOR_CASE {id} narrow={a}/{} full={b}/{} ms={}",
            target.len(),
            target.len(),
            time.elapsed().as_millis()
        );
    }
    eprintln!(
        "ARCHIVE_VECTOR_TOTAL narrow={}/{} full={}/{} active={}/{} forbidden=0 regressions={regressions:?}",
        before.hits, before.total, after.hits, after.total, vector_uses, QUERIES.len()
    );
    assert_eq!(
        vector_uses,
        QUERIES.len(),
        "a full test fell back without vectors"
    );
    assert!(
        after.hits > before.hits,
        "historical vectors gave no net gain"
    );
    assert!(
        regressions.is_empty(),
        "historical vectors suppressed a known answer"
    );
}

#[test]
#[ignore = "requires a local Ollama Qwen model; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_semantic_archive_tests_first_question_with_empty_document_cache() {
    let address =
        std::env::var("MOT_EVAL_OLLAMA_ADDRESS").expect("MOT_EVAL_OLLAMA_ADDRESS not set");
    let pool = archive_pool();
    // Same labels, a second age ordering. Coprime stride permutes the 114
    // candidates without assuming every answer lies in the oldest quarter.
    let permuted: Vec<_> = (0..pool.len())
        .map(|i| pool[i * 17 % pool.len()].clone())
        .collect();
    assert_eq!(permuted.iter().collect::<HashSet<_>>().len(), pool.len());
    let mut before = Score::default();
    let mut after = Score::default();
    let mut regressions = Vec::new();
    let mut exercised = 0;
    for (order, docs) in [("historical", &pool), ("permuted", &permuted)] {
        for &(id, query, expected) in QUERIES {
            let target = target_strings(expected);
            let old = select_hybrid(docs.clone(), query, "", None);
            // A new provider cache for every question, not just a new query
            // vector. The model service remains running across cases.
            let fresh = model(&address);
            let time = Instant::now();
            let attempt = fresh.start("cold-first", &|| true).unwrap();
            let actual = select_with_rankers(
                docs.clone(),
                query,
                "",
                |records| {
                    let rank = attempt.vector_rank(query, records);
                    exercised += usize::from(!rank.is_empty());
                    rank
                },
                |_, _| {},
            );
            let cached = fresh.local_cache_documents();
            let a = before.add(&old, &target, docs);
            let b = after.add(&actual, &target, docs);
            if b < a {
                regressions.push((order, id));
            }
            assert!(cached <= VECTOR_INPUT_LIMIT);
            eprintln!("FIRST_VECTOR_CASE {order}/{id} fallback={a}/{} first={b}/{} cached={cached}/{} ms={}",
                target.len(), target.len(), docs.len(), time.elapsed().as_millis());
        }
    }
    eprintln!(
        "FIRST_VECTOR_TOTAL fallback={}/{} first={}/{} active={exercised}/{} forbidden=0 regressions={regressions:?}",
        before.hits, before.total, after.hits, after.total, 2 * QUERIES.len()
    );
    assert!(exercised > QUERIES.len());
    assert!(after.hits > before.hits, "first query vectors did not help");
    assert!(
        regressions.is_empty(),
        "first query vectors displaced an answer"
    );
}

#[test]
#[ignore = "requires a local Ollama Qwen model; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_semantic_archive_compares_equal_cold_document_budgets() {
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
    let extra: &[(&str, &str, &[&str])] = &[
        (
            "vent",
            "失火那天要从楼上撤，之前找到的开门装置是哪种材质？",
            &["smoke"],
        ),
        (
            "resin",
            "开那个旋纹机关前，要拿松香给哪个轮子做准备？",
            &["seal"],
        ),
        (
            "drum-en",
            "How do I play the percussion lock? Does it matter which face I strike?",
            &["rhythm"],
        ),
        (
            "pair",
            "喝之前怎么处理沼泽的水；冻坏了去哪里找外用药？",
            &["water", "winter"],
        ),
        (
            "mining",
            "哪个买主给磁铁矿付两倍？用原来探过的记录。",
            &["ore"],
        ),
        (
            "wrong-source",
            "东门口令没查过的不要推测，之前如何调准时刻？",
            &["clock"],
        ),
        (
            "missing-ledger",
            "谁拿走了上周写给学徒的委托？只看已核实的记录。",
            &[],
        ),
    ];
    let questions: Vec<_> = QUERIES.iter().chain(extra).collect();
    let query_input: Vec<_> = questions
        .iter()
        .map(|(_, query, _)| format!("{QUERY_INSTRUCTION}{query}"))
        .collect();
    let doc_vectors = embed(&agent, &origin, &pool);
    let query_vectors = embed(&agent, &origin, &query_input);
    let embeddings: HashMap<_, _> = pool.iter().map(String::as_str).zip(&doc_vectors).collect();
    let mut total: [[Score; 2]; 4] = std::array::from_fn(|_| Default::default());
    let orders: Vec<_> = [
        ("historical", 1, 0),
        ("permuted", 17, 0),
        ("offset", 29, 47),
        ("reverse", 113, 113),
    ]
    .into_iter()
    .map(|(name, stride, shift)| {
        let docs: Vec<_> = (0..pool.len())
            .map(|i| pool[(i * stride + shift) % pool.len()].clone())
            .collect();
        (name, docs)
    })
    .collect();
    for (name, docs) in &orders {
        assert_eq!(docs.iter().collect::<HashSet<_>>().len(), pool.len());
        let age: Vec<_> = age_stratified(docs).collect();
        let diverse: Vec<_> = diverse_first(age.iter().copied()).collect();
        for (budget, totals) in [12, 24, 36, 48].into_iter().zip(&mut total) {
            let mut coverage = [0; 2];
            let mut hits = [0; 2];
            let mut possible = 0;
            let mut regressions = Vec::new();
            for ((id, query, expected), query_vector) in
                questions.iter().copied().zip(&query_vectors)
            {
                let expected = target_strings(expected);
                possible += expected.len();
                let mut case_hits = [0; 2];
                for (i, order) in [&age, &diverse].into_iter().enumerate() {
                    let sampled: HashSet<_> = order[..budget].iter().copied().collect();
                    coverage[i] += expected
                        .iter()
                        .filter(|text| sampled.contains(**text))
                        .count();
                    let selected = select_with_rankers(
                        docs.clone(),
                        query,
                        "",
                        |records| {
                            let mut rank = rank_unique(query_vector, records, |text| {
                                sampled.contains(text).then(|| embeddings[text].as_slice())
                            })
                            .unwrap();
                            rank.truncate(PARTIAL_TOP_K);
                            rank
                        },
                        |_, _| {},
                    );
                    case_hits[i] = totals[i].add(&selected, &expected, docs);
                    hits[i] += case_hits[i];
                }
                if case_hits[1] < case_hits[0] {
                    regressions.push(id);
                }
            }
            eprintln!("EQUAL_COLD_CASE {name} budget={budget} coverage={}/{}->{}/{} recall={}/{}->{}/{} regressions={regressions:?}",
                coverage[0], possible, coverage[1], possible, hits[0], possible, hits[1], possible);
            assert!(
                regressions.is_empty(),
                "{name} budget={budget}: {regressions:?}"
            );
        }
    }
    let mut gained = 0;
    for (budget, [age, diverse]) in [12, 24, 36, 48].into_iter().zip(total) {
        eprintln!(
            "EQUAL_COLD_TOTAL budget={budget} age={}/{} diverse={}/{} forbidden=0",
            age.hits, age.total, diverse.hits, diverse.total
        );
        assert!(
            diverse.hits >= age.hits,
            "budget {budget} lost aggregate recall"
        );
        gained += diverse.hits - age.hits;
    }
    assert!(gained > 0, "diversity did not recover any extra facts");
    let questions: Vec<_> = questions
        .into_iter()
        .map(|&(id, query, expected)| (id, query, target_strings(expected)))
        .collect();
    assert_eq!(
        schedule_eval::compare("archive", &orders, &questions, &query_vectors, &embeddings,),
        [true, true]
    );
}
