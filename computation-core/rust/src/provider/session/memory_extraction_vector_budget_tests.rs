//! Fixed encoding work on MiDot's real backpack observations.
use super::*;
use crate::provider::memory_remote::{
    age_stratified, diverse_first, partial_top_k, prioritize_cold_batches, rank_unique,
    PARTIAL_TOP_K, QUERY_INSTRUCTION,
};
use std::collections::HashMap;

pub(super) fn compare_rank_width(pool: &[String], known: &Loot, cases: &[LootCase], address: &str) {
    let address: std::net::SocketAddrV4 = address.parse().unwrap();
    assert!(address.ip().is_loopback() && address.port() != 0);
    let origin = format!("http://{address}");
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .try_proxy_from_env(false)
        .build();
    let embed =
        |input: &[String]| super::super::super::semantic_tests::embed(&agent, &origin, input);
    let mut keys = HashSet::new();
    let documents: Vec<_> = pool
        .iter()
        .map(|record| local_document(record))
        .filter(|text| keys.insert(text.clone()))
        .collect();
    let vectors = embed(&documents);
    let embedding: HashMap<_, _> = documents.iter().map(String::as_str).zip(&vectors).collect();
    let queries: Vec<_> = cases
        .iter()
        .map(|(query, _)| format!("{QUERY_INSTRUCTION}{query}"))
        .collect();
    let queries = embed(&queries);
    let mut interleaved: Vec<_> = pool.iter().step_by(2).cloned().collect();
    interleaved.extend(pool.iter().skip(1).step_by(2).cloned());
    for (name, ordered) in [("chronological", pool), ("interleaved", &interleaved)] {
        for budget in [12, 24, 36, 48, 60, 72, 84, 96] {
            let mut total = [0; 4];
            let mut excluded = [0; 3];
            let mut expected = 0;
            for (&(query, ids), encoded) in cases.iter().zip(&queries) {
                let mut found: [Loot; 4] = Default::default();
                let adaptive = partial_top_k(budget);
                for (i, width) in [PARTIAL_TOP_K, adaptive, adaptive, adaptive]
                    .into_iter()
                    .enumerate()
                {
                    let output = super::super::super::select_with_rankers_policy(
                        ordered.to_vec(),
                        query,
                        "",
                        |records| {
                            let documents: Vec<_> = records
                                .iter()
                                .map(|record| local_document(record))
                                .collect();
                            let mut unique = HashSet::new();
                            let mut queue: Vec<_> = diverse_first(
                                age_stratified(&documents).filter(|text| unique.insert(*text)),
                            )
                            .collect();
                            if i == 3 {
                                prioritize_cold_batches(&mut queue);
                            }
                            let sampled: HashSet<_> = queue.into_iter().take(budget).collect();
                            assert_eq!(sampled.len(), budget);
                            let mut rank = rank_unique(encoded, &documents, |text| {
                                sampled.contains(text).then(|| embedding[text].as_slice())
                            })
                            .unwrap();
                            rank.truncate(width);
                            rank
                        },
                        |_, _| false,
                        i >= 2,
                    );
                    let actual = picked_loot(&output);
                    assert!(actual.is_subset(known), "{name}: {query}: {actual:?}");
                    found[i].extend(
                        actual
                            .into_iter()
                            .filter(|(id, _, _)| ids.contains(&id.as_str())),
                    );
                    total[i] += found[i].len();
                }
                excluded[0] += found[0].difference(&found[1]).count();
                excluded[1] += found[1].difference(&found[2]).count();
                excluded[2] += found[2].difference(&found[3]).count();
                expected += ids.len();
            }
            eprintln!(
                "EXTRACTION_FIXED_VECTORS {name} work={budget} base={}/{expected} adaptive={}/{expected} protected={}/{expected} cold_priority={}/{expected} losses={excluded:?} forbidden=0",
                total[0], total[1], total[2], total[3]
            );
            assert_eq!(
                excluded, [0; 3],
                "fixed budget: {name} with {budget} vectors"
            );
        }
    }
}

pub(super) fn compare_explicit_pairs(
    ns: &str,
    pool: &[String],
    known: &Loot,
    warm: &MemoryRemote,
    new_remote: impl Fn() -> MemoryRemote,
) {
    let semicolon: &[LootCase] = &[
        (
            "那袋带出来的零钱值多少；发蓝的宝石又值多少？",
            &["copper", "gem"],
        ),
        (
            "What did the little pouch contribute; which blue jewel made it into the haul?",
            &["copper", "gem"],
        ),
        (
            "哪颗蓝宝石真的入袋了；did a silver ingot ever go in the pack?",
            &["gem"],
        ),
        (
            "How much was the stashed coin pouch worth; 没捡的圣冠算进背包了吗？",
            &["copper"],
        ),
        ("我们带走银锭了吗；刚才的圣冠到底有没有入袋记录？", &[]),
    ];
    let spoken: &[LootCase] = &[
        ("拿到的铜币袋值多少金？那块蓝石头呢？", &["copper", "gem"]),
        (
            "Which blue jewel made it into our bag? Also, how much did the pouch bring in?",
            &["copper", "gem"],
        ),
        (
            "那块蓝色矿石确实带走了吗？Did we stash any silver?",
            &["gem"],
        ),
        (
            "How valuable was the loose-change pouch? 地上的王冠最后拿了吗？",
            &["copper"],
        ),
        ("银锭装进包了吗？那件圣物最后算成入袋了吗？", &[]),
    ];
    for (form, queries) in [("semicolon", semicolon), ("spoken", spoken)] {
        score_pairs(form, ns, pool, known, warm, &new_remote, queries);
    }
}

fn score_pairs(
    form: &str,
    ns: &str,
    pool: &[String],
    known: &Loot,
    warm: &MemoryRemote,
    new_remote: impl Fn() -> MemoryRemote,
    queries: &[LootCase],
) {
    use super::super::super::{select_ranked, GoalRanks, Ranking};

    let (mut possible, mut warm_hits, mut cold_hits, mut expanded_warm) = (0, 0, 0, 0);
    for &(query, ids) in queries {
        possible += ids.len();
        let hits = |model: &MemoryRemote, ranks: &mut GoalRanks| {
            let attempt = model.start(ns, &|| true).unwrap();
            let selected = select_ranked(
                pool.to_vec(),
                query,
                "",
                Ranking::Remote(&attempt, Some(ranks)),
            );
            let actual = picked_loot(&selected);
            assert!(actual.is_subset(known), "{query}: {actual:?}");
            actual
                .iter()
                .filter(|(id, _, _)| ids.contains(&id.as_str()))
                .count()
        };
        let mut captured = GoalRanks::default();
        let hit_warm = hits(warm, &mut captured);
        expanded_warm += usize::from(!captured.clauses.is_empty());
        let hit_cold = hits(&new_remote(), &mut GoalRanks::default());
        warm_hits += hit_warm;
        cold_hits += hit_cold;
        eprintln!(
            "EXTRACTION_PAIR_CASE {form} {query} first={hit_cold}/{} warm={hit_warm}/{}",
            ids.len(),
            ids.len()
        );
        assert_eq!(hit_warm, ids.len(), "{query}");
    }
    eprintln!(
        "EXTRACTION_PAIR_TOTAL {form} first={cold_hits}/{possible} warm={warm_hits}/{possible} expanded_warm={expanded_warm} forbidden=0"
    );
}
