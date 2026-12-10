//! Equal-document-work A/B of production compound retrieval.
use super::super::super::{select_ranked, Ranking};
use super::*;
use crate::provider::memory_remote::{
    clause_head, query_pair, VectorMatches, MIN_CLAUSE_DOCUMENTS,
};
use std::collections::BTreeMap;

#[path = "memory_clause_ranking_eval.rs"]
mod clause_ranking;
#[path = "memory_semantic_pair_holdout.rs"]
mod new_holdout;
#[path = "memory_spoken_questions_eval.rs"]
mod spoken;

type Question<'a> = (&'a str, &'a str, Vec<&'a str>);

const CASES: &[(&str, &str, &[&str])] = &[
    ("swamp", "喝之前怎么处理沼泽的水；冻坏了去哪里找外用药？", &["water", "winter"]),
    ("lift-and-time", "载重升降怎么配平；星象台的旧钟落后几分？", &["lift", "clock"]),
    ("boats-and-clock", "摆渡在哪等；另外废弃天文台慢多久？", &["ferry", "clock"]),
    ("sawmill-and-credit", "Where is the frostbite salve; 赊账摊主叫什么？", &["winter", "masks"]),
    ("ferry-and-power", "What time can we cross the river; how do I bring my amber battery back to life?", &["ferry", "battery"]),
    ("tripwire-and-drum", "From what material should I get a trap-revealing optic; what is the beat pattern for the musical lock?", &["lens", "rhythm"]),
    ("sell-and-heal", "Where do we sell the coastal ore for the best payout; 被毒蜘蛛咬伤以后应该找什么？", &["ore", "poison"]),
    ("seal-and-pump", "封印要拿哪些零件；how do I isolate the pipes in the glowing chamber?", &["seal", "coolant"]),
    ("exit-and-pay", "那次烟太重怎么开楼上的门；戏团不肯收现金，改用什么结账？", &["smoke", "masks"]),
    ("one-object", "How is swamp water made safe; what consumable does that same device require?", &["water"]),
    ("qualifier", "我想记下发光机房的停水步骤；只需重复之前亲眼看见的数值。", &["coolant"]),
    ("one-unseen", "What did the island drum sequence turn out to be; what did the captain write on the unseen note?", &["rhythm"]),
    ("concealed", "试过的材料里如何解除双螺旋封印；东门警卫巡逻暗号是什么？", &["seal"]),
];

#[test]
#[ignore = "requires a local Ollama Qwen model; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_semantic_pair_compares_clause_embeddings_at_equal_document_work() {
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
    let (pool, held_out) = new_holdout::holdout();
    compare(&agent, &origin, "underwater", pool, &held_out);
    let known: Vec<_> = CASES
        .iter()
        .map(|&(id, query, labels)| (id, query, target_strings(labels)))
        .collect();
    let pool = archive_pool();
    compare(&agent, &origin, "archive", pool.clone(), &known);
    compare_warm_path(&address.to_string(), &pool, &known);
}

fn compare_warm_path(address: &str, pool: &[String], cases: &[Question<'_>]) {
    let remote = model(address);
    warm(&remote, pool);
    let (mut before, mut after, mut active) = (Score::default(), Score::default(), 0);
    for (id, query, expected) in cases {
        let matches = remote
            .start("long-semantic", &|| true)
            .unwrap()
            .vector_matches(query, pool);
        assert!(
            !matches.primary.is_empty(),
            "{id}: primary route not active"
        );
        active += usize::from(!matches.clauses.is_empty());
        let baseline =
            select_with_rankers(pool.to_vec(), query, "", |_| matches.primary, |_, _| {});
        before.add(&baseline, expected, pool);
        let start = Instant::now();
        let attempt = remote.start("long-semantic", &|| true).unwrap();
        let actual = select_ranked(pool.to_vec(), query, "", Ranking::Remote(&attempt, None));
        after.add(&actual, expected, pool);
        for target in expected {
            assert!(
                !baseline.iter().any(|text| text == target)
                    || actual.iter().any(|text| text == target),
                "{id}: lost {target:?}"
            );
        }
        eprintln!("PAIR_WARM {id} elapsed_ms={}", start.elapsed().as_millis());
    }
    eprintln!(
        "PAIR_WARM_TOTAL before={}/{} after={}/{} active_cases={active}",
        before.hits, before.total, after.hits, after.total,
    );
    assert!(active > 0 && after.hits > before.hits);
}

fn compare(
    agent: &ureq::Agent,
    origin: &str,
    suite: &str,
    pool: Vec<String>,
    cases: &[Question<'_>],
) {
    let docs = embed(agent, origin, &pool);
    let embeddings: HashMap<_, _> = pool.iter().map(String::as_str).zip(&docs).collect();
    let queries: Vec<_> = cases
        .iter()
        .flat_map(|(id, text, _)| {
            let [first, second] =
                query_pair(text).unwrap_or_else(|| panic!("expected a pair: {id}"));
            [format!("{QUERY_INSTRUCTION}{text}"), first, second]
        })
        .collect();
    let query_vectors = embed(agent, origin, &queries);
    let mut totals = BTreeMap::<usize, [usize; 4]>::new();
    let mut rotated = pool.clone();
    rotated.rotate_left(47);
    let mut interleaved: Vec<_> = pool.iter().skip(1).step_by(2).cloned().collect();
    interleaved.extend(pool.iter().step_by(2).cloned());
    let orders = [
        ("historical", pool.clone()),
        ("permuted", interleaved),
        ("offset", rotated),
        ("reverse", pool.iter().rev().cloned().collect()),
    ];
    {
        let primary: Vec<_> = query_vectors.iter().step_by(3).cloned().collect();
        let clauses: Vec<_> = query_vectors
            .chunks_exact(3)
            .map(|rows| Some([rows[1].clone(), rows[2].clone()]))
            .collect();
        priority_eval::compare(suite, &orders, cases, &primary, &embeddings, Some(&clauses));
    }
    for (name, records) in orders {
        let ordered: Vec<_> = diverse_first(age_stratified(&records)).collect();
        for budget in [12, 24, 36, 48, 60, 72, 84, 96] {
            let sampled: HashSet<_> = ordered[..budget].iter().copied().collect();
            let total = totals.entry(budget).or_default();
            for ((id, query, expected), vectors) in cases.iter().zip(query_vectors.chunks_exact(3))
            {
                let embedding =
                    |text: &str| sampled.contains(text).then(|| embeddings[text].as_slice());
                let mut primary = rank_unique(&vectors[0], &records, embedding).unwrap();
                primary.truncate(partial_top_k(budget));
                let clauses = if budget >= MIN_CLAUSE_DOCUMENTS {
                    vectors[1..]
                        .iter()
                        .filter_map(|vector| clause_head(vector, &records, embedding))
                        .collect()
                } else {
                    Vec::new()
                };
                let baseline =
                    select_with_rankers(records.clone(), query, "", |_| primary.clone(), |_, _| {});
                let actual = super::super::super::select_with_rankers_policy(
                    records.clone(),
                    query,
                    "",
                    |_| VectorMatches {
                        primary,
                        clauses,
                        clause_cluster: None,
                        scouted_head: None,
                    },
                    |_, _| false,
                    true,
                );
                total[0] += Score::default().add(&baseline, expected, &records);
                total[1] += Score::default().add(&actual, expected, &records);
                for target in expected {
                    assert!(
                        !baseline.iter().any(|text| text == target)
                            || actual.iter().any(|text| text == target),
                        "PAIR_LOSS {suite}/{name}/{id} work={budget} target={target:?}"
                    );
                }
                total[2] += expected.len();
                total[3] += actual
                    .iter()
                    .filter(|text| !baseline.contains(text) && !expected.contains(&text.as_str()))
                    .count();
            }
        }
    }
    for (budget, [before, after, possible, other]) in &totals {
        eprintln!("PAIR_EQUAL_WORK {suite} work={budget} before={before}/{possible} after={after}/{possible} other_added={other}");
    }
    assert!(totals.values().any(|[old, new, ..]| new > old));
}
