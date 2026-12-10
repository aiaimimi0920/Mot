use super::*;
use crate::provider::memory_remote::local_document;

type Loot = BTreeSet<(String, String, u64)>;
type LootCase = (&'static str, &'static [&'static str]);

#[path = "memory_extraction_vector_budget_tests.rs"]
mod fixed_vector_budget;

fn picked_loot(memories: &[String]) -> Loot {
    memories
        .iter()
        .flat_map(|text| {
            let record: Value = serde_json::from_str(text).unwrap();
            let Some(items) = record["seen"]["dungeon_extraction"]["backpack_items"].as_array()
            else {
                return Vec::new();
            };
            items
                .iter()
                .map(|item| {
                    (
                        item["id"].as_str().unwrap().to_owned(),
                        item["name"].as_str().unwrap().to_owned(),
                        item["gold"].as_u64().unwrap(),
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
#[ignore = "requires local MiDot replay; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_extraction_game_replay_recalls_loot_after_distinct_history_pressure() {
    let replay = read_capture("MOT_EXTRACTION_MEMORY_REPLAY");
    let frames = replay["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 10);
    assert_eq!(
        frames.last().unwrap()["extracted_gold"].as_f64(),
        Some(45.0)
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (provider, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let known = Loot::from([
        ("copper".into(), "铜币袋".into(), 15),
        ("gem".into(), "蓝宝石".into(), 30),
    ]);
    let module = "dungeon_extraction";
    for (i, world) in frames.iter().enumerate() {
        push_context(
            &provider,
            &format!("extraction:game:{i}"),
            projection(module, 1, i as u64 + 1, world),
        );
    }

    // The target facts are real game projections. The newer frame stream is
    // deliberately synthetic: it stresses retention and naturally flushes
    // the in-session observation window without simulating a new game epoch.
    let mut current = Value::Null;
    for i in 0..144 {
        current = projection(
            "field_reports",
            1,
            (frames.len() + i + 1) as u64,
            &json!({"entries":[{"report_id":i,"label":"wind reading","value":i}]}),
        );
        push_context(
            &provider,
            &format!("extraction:pressure:{i}"),
            current.clone(),
        );
    }
    let narrow = provider.store.recall_for_epoch(&ns, 1, 96);
    assert_eq!(narrow.len(), 96);
    assert!(picked_loot(&narrow).is_empty());
    assert!(session
        .lock()
        .unwrap()
        .epoch_observations
        .iter()
        .all(|obs| { obs["seen"][module]["backpack_items"].is_null() }));

    let authorized = provider
        .store
        .recall_for_epoch(&ns, 1, MEMORY_HISTORY_LIMIT);
    let stored = picked_loot(&authorized);
    assert_eq!(stored, known);
    let cases: &[LootCase] = &[
        ("铜币袋是从地牢带走的吗？", &["copper"]),
        ("蓝宝石值多少金？", &["gem"]),
        ("蓝宝石和铜币袋的金额分别是多少？", &["copper", "gem"]),
        ("Which gem did we actually pick up?", &["gem"]),
        ("How much was the copper worth?", &["copper"]),
        (
            "Compare the gem and copper from the extraction",
            &["copper", "gem"],
        ),
        ("别再捡了，我之前收入背包的蓝宝石是多少钱？", &["gem"]),
        ("我最初拿到的铜币袋后来进背包了吗？", &["copper"]),
        ("有没有捡到王冠圣物？不要把地上的算进去。", &[]),
        ("Did we take any silver?", &[]),
    ];
    let mut counts = [0; 2];
    for &(query, ids) in cases {
        let output = provider.compose_epoch_memories(
            &session,
            &ns,
            1,
            &current,
            &[],
            &HashSet::new(),
            Some(query),
        );
        let got = picked_loot(&output);
        assert!(got.is_subset(&known), "misattributed a pickup: {got:?}");
        let hits = got
            .iter()
            .filter(|(id, _, _)| ids.contains(&id.as_str()))
            .count();
        eprintln!("EXTRACTION_MEMORY_CASE {query} hit={hits}/{}", ids.len());
        counts[0] += hits;
        counts[1] += ids.len();
    }
    eprintln!(
        "EXTRACTION_MEMORY_TOTAL narrow=0/{} production={}/{} forbidden=0",
        counts[1], counts[0], counts[1]
    );
    assert_eq!(counts, [10, 10]);
    if let Ok(address) = std::env::var("MOT_EVAL_GAME_OLLAMA_ADDRESS") {
        compare_extraction_semantics(&ns, &authorized, &known, &address);
    }

    let reset = projection(module, 2, 1, &replay["reset"]);
    push_context(&provider, "extraction:reset", reset.clone());
    assert!(picked_loot(&provider.compose_epoch_memories(
        &session,
        &ns,
        2,
        &reset,
        &[],
        &HashSet::new(),
        Some("上局带走了蓝宝石和铜币袋吗？"),
    ))
    .is_empty());
}

fn compare_extraction_semantics(ns: &str, pool: &[String], known: &Loot, address: &str) {
    let remote_model = || {
        MemoryRemote::new(
            MemorySearchConfig::default()
                .with_local_embedding(address, "qwen3-embedding:0.6b")
                .unwrap(),
        )
    };
    let remote = remote_model();
    let expected_cache = pool
        .iter()
        .map(|text| local_document(text))
        .collect::<HashSet<_>>()
        .len();
    assert!(expected_cache > 96);
    let cases: &[LootCase] = &[
        ("Did we take any loose change in a pouch?", &["copper"]),
        ("Which blue jewel ended up in our satchel?", &["gem"]),
        ("那块亮晶晶的蓝色矿物值多少钱？", &["gem"]),
        ("记得装零钱的布包值多少吗？", &["copper"]),
        (
            "What were the two things we pocketed worth?",
            &["copper", "gem"],
        ),
        ("王冠只是放在地上的吗？别把没拿的算成入袋。", &[]),
    ];
    let mut warm = false;
    for pass in 1..=16 {
        let attempt = remote.start(ns, &|| true).unwrap();
        let ranked = attempt.vector_rank(cases[0].0, pool);
        let cached = remote.local_cache_documents();
        eprintln!("EXTRACTION_VECTOR_WARMUP pass={pass} cache={cached}/{expected_cache}");
        if !ranked.is_empty() && cached == expected_cache {
            warm = true;
            break;
        }
    }
    assert!(warm, "MiDot extraction vector cache did not converge");

    let [a, first, b] =
        score_extraction_semantics("original", ns, pool, known, cases, &remote, &remote_model);
    assert!(
        b > a,
        "local vectors did not help real MiDot evidence under pressure"
    );
    assert!(
        first > a,
        "first query vectors did not help real MiDot evidence"
    );

    // Independent formulations on the same recorded events. Do not mix these
    // scores into the original vector gate or tune ranking on these questions.
    let holdout: &[LootCase] = &[
        (
            "Did the little sack of coins make it into our haul?",
            &["copper"],
        ),
        ("那颗发蓝的宝贝最后是带出去了，还是落在地上？", &["gem"]),
        (
            "What were the actual values of the stone and the coin purse we escaped with?",
            &["gem", "copper"],
        ),
        (
            "我说的不是摆着看的王冠，是那颗蓝闪闪的东西。最后带走的那件值多少？",
            &["gem"],
        ),
        (
            "Did we ever stash a silver ingot, not just see one on the floor?",
            &[],
        ),
        ("别把展示过的当成战利品；背包里有没有圣冠的记录？", &[]),
    ];
    let [baseline, initial, warmed] =
        score_extraction_semantics("holdout", ns, pool, known, holdout, &remote, &remote_model);
    assert!(warmed > baseline, "holdout got no semantic recall benefit");
    assert!(initial >= baseline, "holdout lost first-query recall");
    fixed_vector_budget::compare_explicit_pairs(ns, pool, known, &remote, &remote_model);
    let all: Vec<_> = cases.iter().chain(holdout).copied().collect();
    fixed_vector_budget::compare_rank_width(pool, known, &all, address);
}

fn score_extraction_semantics(
    suite: &str,
    ns: &str,
    pool: &[String],
    known: &Loot,
    cases: &[LootCase],
    remote: &MemoryRemote,
    remote_model: impl Fn() -> MemoryRemote,
) -> [usize; 3] {
    let mut total = 0;
    let mut a = 0;
    let mut b = 0;
    let mut first = 0;
    for &(query, ids) in cases {
        let count = |records: &[String]| {
            let loot = picked_loot(records);
            assert!(
                loot.is_subset(known),
                "{query}: misattributed a pickup {loot:?}"
            );
            loot.iter()
                .filter(|(id, _, _)| ids.contains(&id.as_str()))
                .count()
        };
        let baseline = count(&select_hybrid(pool.to_vec(), query, "", None));
        let attempt = remote.start(ns, &|| true).unwrap();
        let ranked = super::super::select_with_rankers(
            pool.to_vec(),
            query,
            "",
            |records| {
                let ranking = attempt.vector_rank(query, records);
                assert!(
                    !ranking.is_empty(),
                    "MiDot query did not exercise vectors: {query}"
                );
                ranking
            },
            |_, _| {},
        );
        let with_vector = count(&ranked);
        assert!(with_vector >= baseline, "MiDot vector regression: {query}");
        let cold = remote_model();
        let attempt = cold.start(ns, &|| true).unwrap();
        let first_hit = count(&select_hybrid(pool.to_vec(), query, "", Some(&attempt)));
        assert!(
            first_hit >= baseline,
            "MiDot cold vector regression: {query}"
        );
        eprintln!(
            "EXTRACTION_VECTOR_CASE suite={suite} {query} lexical={baseline}/{n} first={first_hit}/{n} warm={with_vector}/{n} first_cache={}",
            cold.local_cache_documents(),
            n = ids.len()
        );
        total += ids.len();
        a += baseline;
        b += with_vector;
        first += first_hit;
    }
    eprintln!(
        "EXTRACTION_VECTOR_TOTAL suite={suite} lexical={a}/{total} first={first}/{total} warm={b}/{total} warm_active={} forbidden=0",
        cases.len()
    );
    [a, first, b]
}
