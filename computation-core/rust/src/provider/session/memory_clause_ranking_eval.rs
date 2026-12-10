//! Same-document A/B for compound questions with answer-like distractors.
use super::*;
use crate::provider::memory_remote::{clause_matches, prioritize_cold_batches};

const REPHRASED: &str = "Instruct: Find a past gameplay note that gives the specific answer to the player's question, even if written in another language. Notes that merely mention the same subject are not answers.\nQuery: ";
const POLICIES: [&str; 7] = [
    "current",
    "plain",
    "cross_language",
    "close_cluster",
    "covered_tight_cluster",
    "covered_separated_cluster",
    "production_cluster",
];

#[test]
#[ignore = "requires a local Ollama Qwen model; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_semantic_pair_compares_clause_rank_quality() {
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
    let archive: Vec<_> = CASES
        .iter()
        .map(|&(id, query, labels)| (id, query, target_strings(labels)))
        .collect();
    let archive_pool = archive_pool();
    compare_warm(&address.to_string(), &archive_pool, &archive);
    let (underwater_pool, underwater) = new_holdout::holdout();
    let (market_pool, market) = market();
    for (name, pool, cases) in [
        ("archive", archive_pool, archive),
        ("underwater", underwater_pool, underwater),
        ("market", market_pool, market),
    ] {
        compare(&agent, &origin, name, pool, &cases);
    }
}

fn compare_warm(address: &str, pool: &[String], cases: &[Question<'_>]) {
    let remote = model(address);
    warm(&remote, pool);
    let (mut baseline, mut current) = (Score::default(), Score::default());
    for (id, query, expected) in cases {
        let attempt = remote.start("long-semantic", &|| true).unwrap();
        assert_eq!(remote.local_cache_documents(), pool.len(), "{id}: not warm");
        let VectorMatches {
            primary,
            clauses,
            clause_cluster,
            ..
        } = attempt.vector_matches(query, pool);
        assert!(!primary.is_empty(), "{id}: primary missing");
        let pick = |cluster| {
            super::super::super::super::select_with_rankers_policy(
                pool.to_vec(),
                query,
                "",
                |docs| {
                    assert_eq!(docs, pool);
                    VectorMatches {
                        primary: primary.clone(),
                        clauses: clauses.clone(),
                        clause_cluster: cluster,
                        scouted_head: None,
                    }
                },
                |_, _| false,
                true,
            )
        };
        let before = pick(None);
        let after = pick(clause_cluster);
        baseline.add(&before, expected, pool);
        current.add(&after, expected, pool);
        for item in &before {
            if expected.contains(&item.as_str()) {
                assert!(after.contains(item), "{id}: lost {item:?}");
            }
        }
        for item in &after {
            assert!(
                before.contains(item) || expected.contains(&item.as_str()),
                "{id}: added non-answer {item:?}"
            );
        }
    }
    eprintln!(
        "CLAUSE_WARM before={}/{} after={}/{}",
        baseline.hits, baseline.total, current.hits, current.total
    );
    assert!(current.hits > baseline.hits, "no live cluster improvement");
}

fn compare(
    agent: &ureq::Agent,
    origin: &str,
    suite: &str,
    pool: Vec<String>,
    cases: &[Question<'_>],
) {
    let docs = embed(agent, origin, &pool);
    let map: HashMap<_, _> = pool.iter().map(String::as_str).zip(&docs).collect();
    let queries: Vec<_> = cases
        .iter()
        .flat_map(|(id, query, _)| {
            let [a, b] = query_pair(query).unwrap_or_else(|| panic!("no split: {id}"));
            let [first, second] = [&a, &b].map(|input| input.split_once("\nQuery: ").unwrap().1);
            [
                format!("{QUERY_INSTRUCTION}{query}"),
                format!("{QUERY_INSTRUCTION}{first}"),
                format!("{QUERY_INSTRUCTION}{second}"),
                format!("{REPHRASED}{first}"),
                format!("{REPHRASED}{second}"),
                a,
                b,
            ]
        })
        .collect();
    let rows = embed(agent, origin, &queries);
    let mut totals = BTreeMap::<usize, [[usize; 6]; POLICIES.len()]>::new();
    let mut rotated = pool.clone();
    rotated.rotate_left(37);
    for (order, records) in [
        ("original", pool.clone()),
        ("reverse", pool.iter().rev().cloned().collect()),
        ("offset", rotated),
    ] {
        let mut queue: Vec<_> = diverse_first(age_stratified(&records)).collect();
        prioritize_cold_batches(&mut queue);
        for budget in [24, 36, 48, 72, 96, pool.len()] {
            let sampled: HashSet<_> = queue[..budget].iter().copied().collect();
            let lookup = |text: &str| sampled.contains(text).then(|| map[text].as_slice());
            let totals = totals.entry(budget).or_default();
            for ((id, query, expected), vectors) in cases.iter().zip(rows.chunks_exact(7)) {
                let mut primary = rank_unique(&vectors[0], &records, lookup).unwrap();
                if budget != pool.len() {
                    primary.truncate(partial_top_k(budget));
                }
                let heads = |subquestions: &[Vec<f64>]| {
                    subquestions
                        .iter()
                        .filter_map(|row| clause_head(row, &records, lookup))
                        .collect::<Vec<_>>()
                };
                let old = heads(&vectors[5..7]);
                let mut close = old.clone();
                for row in &vectors[5..7] {
                    if clause_head(row, &records, lookup).is_some() {
                        continue;
                    }
                    let leader = leaderboard(row, &records, lookup);
                    if let [(first, best), (_, next), (third, score), ..] = leader[..] {
                        if best >= 0.50 && best - next <= 0.035 && best - score <= 0.035 {
                            close.extend([first, third]);
                        }
                    }
                }
                let choice = |clauses: Vec<usize>, clause_cluster| {
                    super::super::super::super::select_with_rankers_policy(
                        records.clone(),
                        query,
                        "",
                        |_| VectorMatches {
                            primary: primary.clone(),
                            clauses,
                            clause_cluster,
                            scouted_head: None,
                        },
                        |_, _| false,
                        true,
                    )
                };
                let before = choice(old.clone(), None);
                let covered_cluster = |spread, gap| -> Vec<usize> {
                    let mut extra = None;
                    for row in &vectors[5..7] {
                        let leader = leaderboard(row, &records, lookup);
                        if let [(first, best), (second, _), (third, score), (_, next), ..] =
                            leader[..]
                        {
                            if best - score <= spread
                                && score - next >= gap
                                && before.contains(&records[first])
                                && before.contains(&records[second])
                                && !before.contains(&records[third])
                            {
                                let separation = score - next;
                                if extra.is_none_or(|(_, prior)| separation > prior) {
                                    extra = Some((third, separation));
                                }
                            }
                        }
                    }
                    old.iter()
                        .copied()
                        .chain(extra.map(|(index, _)| index))
                        .collect()
                };
                let tight = covered_cluster(0.025, 0.025);
                let separated = covered_cluster(0.035, 0.018);
                let (production_heads, cluster) = clause_matches(&vectors[5..7], &records, lookup);
                assert_eq!(production_heads, old);
                let alternatives = [
                    old,
                    heads(&vectors[1..3]),
                    heads(&vectors[3..5]),
                    close,
                    tight,
                    separated,
                    production_heads,
                ];
                if suite == "archive" && order == "original" && budget == 96 && *id == "swamp" {
                    for lane in [5, 1, 3] {
                        let top = leaderboard(&vectors[lane], &records, lookup);
                        for (rank, &(i, score)) in top.iter().take(6).enumerate() {
                            let text = &records[i];
                            eprintln!("CLAUSE_TRACE lane={lane} rank={} score={score:.3} selected={} {text:?}", rank + 1, before.contains(text));
                        }
                    }
                }
                for (i, heads) in alternatives.into_iter().enumerate() {
                    let total = &mut totals[i];
                    let actual = if i == 0 {
                        before.clone()
                    } else {
                        choice(
                            heads,
                            if i == POLICIES.len() - 1 {
                                cluster
                            } else {
                                None
                            },
                        )
                    };
                    total[0] += Score::default().add(&actual, expected, &records);
                    total[1] += expected.len();
                    total[2] += expected
                        .iter()
                        .filter(|text| {
                            !actual.iter().any(|a| a == **text)
                                && before.iter().any(|b| b == **text)
                        })
                        .count();
                    total[3] += actual
                        .iter()
                        .filter(|text| !before.contains(text) && !expected.contains(&text.as_str()))
                        .count();
                    total[4] += if expected.is_empty() {
                        actual.iter().filter(|text| !before.contains(text)).count()
                    } else {
                        0
                    };
                    total[5] += expected
                        .iter()
                        .filter(|text| sampled.contains(**text))
                        .count();
                    if i >= 4 {
                        for item in actual.iter().filter(|text| !before.contains(text)) {
                            let context: Vec<_> = vectors[5..7]
                                .iter()
                                .map(|vector| {
                                    leaderboard(vector, &records, lookup)
                                        .into_iter()
                                        .take(4)
                                        .map(|(i, score)| (format!("{score:.3}"), &records[i]))
                                        .collect::<Vec<_>>()
                                })
                                .collect();
                            eprintln!("CLAUSE_ADD {suite}/{order}/{id} work={budget} arm={} labeled={} {item:?} context={context:?}", POLICIES[i], expected.contains(&item.as_str()));
                        }
                    }
                }
            }
        }
    }
    for (budget, totals) in totals {
        let production = totals[POLICIES.len() - 1];
        assert_eq!(&production[2..5], &[0, 0, 0], "{suite}/{budget}");
        if suite == "archive" && matches!(budget, 72 | 96) {
            assert!(production[0] > totals[0][0], "{suite}/{budget}");
        }
        for (i, [hits, possible, lost, other, unseen, covered]) in totals.into_iter().enumerate() {
            eprintln!("CLAUSE_RANK {suite} work={budget} arm={} hits={hits}/{possible} lost={lost} other={other} unseen={unseen} covered={covered}", POLICIES[i]);
        }
    }
}

fn leaderboard<'a>(
    query: &[f64],
    records: &[String],
    lookup: impl Fn(&str) -> Option<&'a [f64]>,
) -> Vec<(usize, f64)> {
    rank_unique(query, records, &lookup)
        .unwrap()
        .into_iter()
        .take(6)
        .map(|i| {
            (
                i,
                query
                    .iter()
                    .zip(lookup(&records[i]).unwrap())
                    .map(|(a, b)| a * b)
                    .sum(),
            )
        })
        .collect()
}

fn market() -> (Vec<String>, Vec<Question<'static>>) {
    let notes = [
        "北码头的缉私岗只在第三声雾钟之后才收红封条，用第一声钟只会退件。",
        "During shop haggling, remind me once before accepting a deal below eighty coins; do not make offers on my behalf.",
        "When our lantern goes out in the flooded market, open the valve under the counter; the wick is designed to float back up.",
        "拱市收摊后三楼的小门走不通，结伴去钟架后面转一下黑把手，能放下外梯。",
        "白色药包受潮后得先放在茶摊旁晾着，不要直接放到铁炉口。",
        "The spice scale for the purple barrel requires a copper disk. A silver disk is calibration stock only.",
        "Glass tokens from the night bazaar can be exchanged for wool at the west warehouse after the weather flag turns blue.",
        "敲锣的老板不是周渭，周渭是举着旧花伞、靠在井栏边数珠子的人。",
    ];
    let noise = [
        "第一声雾钟之后，北码头的工人从红箱子取了白封条。",
        "The merchant quoted seventy coins, but the offer did not include freight.",
        "A flooded alley has a lamp keeper who sells spare cotton wicks.",
        "二楼外梯上积着湿草，钟架的小铜钮已经生锈。",
        "药铺收到了装在白袋里的红茶，火炉仍在通风。",
        "The fruit scale on the red barrel needs a brass weight before trade.",
        "夜市摊贩看到蓝色天气旗就把秤放进木柜，西仓没有开门。",
        "周渭到了集市，没有在戏台那边找到敲小锣的人。",
        "A guest tucked the summons into a sealed leather wallet.",
        "An auction runner cannot tell us what is in the box until the bid is paid.",
    ];
    let mut pool: Vec<_> = (0..96)
        .map(|i| format!("{}（拱市旁记 {}）", noise[i % noise.len()], i + 1))
        .collect();
    for (i, note) in notes.iter().enumerate() {
        pool.insert(3 + 12 * i, (*note).into());
    }
    let cases = [
        (
            "wax-and-price",
            "When will the harbor accept the red paper? 低价还价要怎么提醒我？",
            vec![notes[0], notes[1]],
        ),
        (
            "light-and-exit",
            "积水把灯弄灭了怎么弄？ What's the way out after stalls close?",
            vec![notes[2], notes[3]],
        ),
        (
            "dry-and-scale",
            "What do I do with the wet medicine? 紫色货桶要用哪种砝码？",
            vec![notes[4], notes[5]],
        ),
        (
            "tokens-and-person",
            "玻璃钱能换什么？ Which of them is actually Wei?",
            vec![notes[6], notes[7]],
        ),
        (
            "exit-and-price",
            "三楼旁边怎么从外面下去？ Who should make the trade offer?",
            vec![notes[3], notes[1]],
        ),
        (
            "same-scale",
            "What fits the spice scale? Is the silver disk the one I need?",
            vec![notes[5]],
        ),
        (
            "one-unseen",
            "What should I leave away from the stove? What was inside the sealed summons?",
            vec![notes[4]],
        ),
        (
            "hidden",
            "那只会浮上来的灯芯怎么放出来？ 东门警卫巡逻暗号是什么？",
            vec![notes[2]],
        ),
        (
            "no-answer",
            "拍卖箱里藏的是谁的戒指？ 赌局账本上哪笔用的是伪币？",
            vec![],
        ),
    ];
    (pool, cases.to_vec())
}
