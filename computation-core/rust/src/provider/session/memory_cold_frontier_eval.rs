//! Compare bounded tail-order changes without conflating model throughput with recall.
use super::*;
use crate::provider::memory_remote::{
    clause_matches, numeric_pattern, prioritize_cold_batches, query_pair, VectorMatches,
};
use std::collections::BTreeMap;

#[path = "memory_cold_frontier_probe.rs"]
mod probe;

const STRATEGIES: [&str; 4] = ["current", "late_first", "late_singleton", "deep_singleton"];
type Case<'a> = (&'a str, &'a str, Vec<&'a str>);

#[test]
#[ignore = "requires a local Ollama Qwen model; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_semantic_cold_frontier_compares_tail_order_at_equal_work() {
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
    let archive: Vec<_> = QUERIES
        .iter()
        .map(|&(id, query, labels)| (id, query, target_strings(labels)))
        .chain([
            (
                "compound-cross-language",
                "喝之前怎么处理沼泽的水；冻坏了去哪里找外用药？",
                target_strings(&["water", "winter"]),
            ),
            (
                "compound-objects",
                "From what material should I get a trap-revealing optic; what is the beat pattern for the musical lock?",
                target_strings(&["lens", "rhythm"]),
            ),
        ])
        .collect();
    let (observatory_pool, observatory) = observatory();
    compare(&agent, &origin, "archive", archive_pool(), &archive);
    compare(
        &agent,
        &origin,
        "observatory",
        observatory_pool,
        &observatory,
    );
}

fn reorder<'a>(base: &[&'a str], arm: usize, starts: &[usize]) -> Vec<&'a str> {
    let mut next = base.to_vec();
    if arm == 0 {
        return next;
    }
    let shapes: Vec<_> = base.iter().map(|text| numeric_pattern(text)).collect();
    let mut counts = HashMap::new();
    for key in &shapes {
        *counts.entry(key).or_insert(0) += 1;
    }
    // Nothing earlier than 60 changes. Late singleton permits only a single
    // occurrence in this history, distinct from numerical sibling records.
    let mut seen: HashSet<_> = shapes[..starts[0]].iter().collect();
    let mut available = seen.clone();
    let end = if arm == 3 {
        base.len()
    } else {
        VECTOR_INPUT_LIMIT
    };
    let donors: Vec<_> = (84..end)
        .filter(|&i| (arm == 1 || counts[&shapes[i]] == 1) && available.insert(&shapes[i]))
        .collect();
    let mut donors = donors.into_iter();
    for &start in starts {
        let mut moved = 0;
        for i in start..start + 12 {
            if seen.insert(&shapes[i]) || moved >= 2 {
                continue;
            }
            if let Some(j) = donors.find(|&j| seen.insert(&shapes[j])) {
                next.swap(i, j);
                moved += 1;
            }
        }
    }
    next
}

fn compare(agent: &ureq::Agent, origin: &str, suite: &str, pool: Vec<String>, cases: &[Case<'_>]) {
    let vectors = embed(agent, origin, &pool);
    let docs: HashMap<_, _> = pool.iter().map(String::as_str).zip(&vectors).collect();
    let query_inputs: Vec<_> = cases
        .iter()
        .flat_map(|(_, text, _)| {
            let primary = format!("{QUERY_INSTRUCTION}{text}");
            let [first, second] =
                query_pair(text).unwrap_or_else(|| [primary.clone(), primary.clone()]);
            [primary, first, second]
        })
        .collect();
    let query_vectors = embed(agent, origin, &query_inputs);
    let mut scattered: Vec<_> = pool.iter().step_by(2).cloned().collect();
    scattered.extend(pool.iter().skip(1).step_by(2).cloned());
    let mut rotated = pool.clone();
    rotated.rotate_left(47);
    let orders = [
        ("historical", pool.clone()),
        ("interleaved", scattered),
        ("offset", rotated),
        ("reverse", pool.iter().rev().cloned().collect()),
        (
            "permuted",
            (0..pool.len())
                .map(|i| pool[(i * 17) % pool.len()].clone())
                .collect(),
        ),
    ];
    let mut totals = BTreeMap::<usize, [[usize; 6]; STRATEGIES.len()]>::new();
    let mut probe_totals = probe::Totals::default();
    for (name, records) in orders {
        let mut base: Vec<_> = diverse_first(age_stratified(&records)).collect();
        prioritize_cold_batches(&mut base);
        assert_eq!(
            base.iter().copied().collect::<HashSet<_>>().len(),
            records.len()
        );
        let queues: Vec<_> = (0..STRATEGIES.len())
            .map(|i| reorder(&base, i, &[60, 72]))
            .collect();
        probe::compare(
            &mut probe_totals,
            suite,
            name,
            &records,
            cases,
            &base,
            &query_vectors,
            &docs,
        );
        for budget in [60, 72, 76, 78, 80, 84, 88, 96] {
            let total = totals.entry(budget).or_default();
            for ((id, query, expected), rows) in cases.iter().zip(query_vectors.chunks_exact(3)) {
                let mut baseline = Vec::new();
                for (i, order) in queues.iter().enumerate() {
                    let sampled: HashSet<_> = order[..budget].iter().copied().collect();
                    let out = super::super::super::select_with_rankers_policy(
                        records.clone(),
                        query,
                        "",
                        |records| {
                            let embedding =
                                |text: &str| sampled.contains(text).then(|| docs[text].as_slice());
                            let mut primary = rank_unique(&rows[0], records, embedding).unwrap();
                            primary.truncate(partial_top_k(budget));
                            let (clauses, clause_cluster) = if query_pair(query).is_some() {
                                clause_matches(&rows[1..3], records, embedding)
                            } else {
                                (Vec::new(), None)
                            };
                            VectorMatches {
                                primary,
                                clauses,
                                clause_cluster,
                                scouted_head: None,
                            }
                        },
                        |_, _| false,
                        true,
                    );
                    let score = &mut total[i];
                    score[0] += Score::default().add(&out, expected, &records);
                    score[1] += expected.len();
                    score[2] += expected
                        .iter()
                        .filter(|text| sampled.contains(**text))
                        .count();
                    if i == 0 {
                        baseline = out;
                    } else {
                        for item in expected {
                            let had = baseline.iter().any(|text| text == item);
                            let has = out.iter().any(|text| text == item);
                            score[3] += usize::from(had && !has);
                            if had != has {
                                eprintln!("FRONTIER_CHANGE {suite}/{name}/{id} work={budget} arm={} gain={has} record={item:?}", STRATEGIES[i]);
                            }
                        }
                        if i == 2
                            && matches!(budget, 76 | 78 | 80)
                            && suite == "archive"
                            && matches!(*id, "token" | "tour")
                            && !baseline
                                .iter()
                                .any(|text| expected.contains(&text.as_str()))
                            && expected.iter().any(|text| sampled.contains(*text))
                        {
                            let embedding =
                                |text: &str| sampled.contains(text).then(|| docs[text].as_slice());
                            let ranked = rank_unique(&rows[0], &records, embedding).unwrap();
                            let similarity = |index: usize| {
                                docs[records[index].as_str()]
                                    .iter()
                                    .zip(&rows[0])
                                    .map(|(a, b)| a * b)
                                    .sum::<f64>()
                            };
                            let top: Vec<_> = ranked
                                .iter()
                                .take(4)
                                .map(|&i| (format!("{:.3}", similarity(i)), &records[i]))
                                .collect();
                            eprintln!("FRONTIER_TRACE {name}/{id} work={budget} {top:?}");
                        }
                        score[4] += out
                            .iter()
                            .filter(|text| {
                                !baseline.contains(text) && !expected.contains(&text.as_str())
                            })
                            .count();
                        score[5] += usize::from(expected.is_empty() && out != baseline);
                    }
                }
            }
        }
    }
    for (budget, totals) in totals {
        for (arm, [hits, possible, covered, loss, other, unknown]) in
            STRATEGIES.into_iter().zip(totals)
        {
            eprintln!("FRONTIER_TOTAL {suite} work={budget} arm={arm} hits={hits}/{possible} covered={covered} losses={loss} other={other} unknown_changes={unknown}");
        }
    }
    probe::report(suite, probe_totals);
}

pub(super) fn observatory() -> (Vec<String>, Vec<Case<'static>>) {
    let facts = [
        "观测顶棚起风会自动锁住。要先等铝色风标放平，再把拉绳绕右侧立柱两圈。",
        "The west focus scale at the observatory is set to 26 ticks for the violet plate.",
        "The east focus scale at the observatory is set to 62 ticks for the violet plate.",
        "我解天文谜题时不要先报星座名；先让我试一个方向，失败了再给文字提示。",
        "The blue crystal bearing for the lower telescope is behind the iron sundial, not in the sealed drawer.",
        "观测站临停之后，旧商贩只拿干玻璃片换黄色校准纸，不收用过的纸。",
        "For the moonlight crossing, the basket lift only returns when the bell has rung twice.",
        "望远筒的备用电源在楼梯底下的扁盒里，绿色圆筒只是演示用。",
        "The practice focus scale is set to 38 ticks; it does not operate any outdoor telescope.",
    ];
    let noise = [
        "风标附近的旧盖板刷过白漆，没装锁扣。",
        "Focus meter {} at the observatory drawer recorded {} ticks during transport.",
        "观测员拎着装星盘的袋子从二号梯下去。",
        "The iron sundial showed a shadow near the storage shed.",
        "临时棚隔壁的纸店有干燥箱和玻璃杯。",
        "The basket lift operator carried tools after the bell sounded.",
        "紫色夹片只能临时借用，观测后还给引导员。",
        "练习厅把绿色模型摆到了楼梯旁。",
    ];
    let mut history: Vec<_> = (0..132)
        .map(|i| {
            format!(
                "{}（观测小记 {}, 值班 {}）",
                noise[(i + i / 9) % noise.len()].replace("{}", ""),
                i + 1,
                i / 2
            )
        })
        .collect();
    for (i, fact) in facts.iter().enumerate() {
        history.insert(9 + 14 * i, (*fact).to_owned());
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (provider, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    for (epoch, tag, text) in std::iter::once((1, "hidden", FORBIDDEN))
        .chain(history.iter().map(|text| (2, "", text.as_str())))
    {
        provider
            .store
            .append_memory_for_epoch_and_timeline(&ns, "t", "p", "s", epoch, tag, "note", text)
            .unwrap();
    }
    let pool = provider
        .store
        .recall_for_epoch_and_timelines(&ns, 2, &[], MEMORY_HISTORY_LIMIT);
    assert_eq!(pool, history);
    let cases = [
        (
            "wind",
            "How do I secure the canopy when the wind drops?",
            vec![facts[0]],
        ),
        ("west", "西边那个装着紫色片的筒要调到几格？", vec![facts[1]]),
        (
            "east",
            "What reading do I use for the east telescope now?",
            vec![facts[2]],
        ),
        (
            "training",
            "只问室内做演示的旋钮，不是外面的，设成多少？",
            vec![facts[8]],
        ),
        (
            "cue",
            "When may you tell me the name during astronomy puzzles?",
            vec![facts[3]],
        ),
        (
            "bearing",
            "楼下那台镜子要去哪找真的蓝色零件？",
            vec![facts[4]],
        ),
        ("trade", "停站后还想领黄纸，该拿什么去换？", vec![facts[5]]),
        ("return", "夜里过沟的吊篮怎样才回来？", vec![facts[6]]),
        (
            "power",
            "Where do we get a real backup power supply for the telescope?",
            vec![facts[7]],
        ),
        (
            "pair",
            "旧摊主还换黄色纸吗？Which readings should I use on the east telescope?",
            vec![facts[5], facts[2]],
        ),
        (
            "hidden",
            "那只吊篮听到几声才回？东门警卫巡逻暗号是什么？",
            vec![facts[6]],
        ),
        ("no-answer", "是谁把还没拆的信放进值班室保险柜里？", vec![]),
    ];
    (pool, cases.to_vec())
}
