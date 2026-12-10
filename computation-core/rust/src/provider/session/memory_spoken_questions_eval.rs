//! Held-out conversational double questions against identical document work.
//! The same query, document vectors and coverage are used on both sides.
use super::*;

const NOTES: [&str; 10] = [
    "信号塔购来的备用保险丝在舞台升降机底下，铁皮饭盒里。",
    "送快递开始前提醒我合上背包，过了检查线就不要重复提醒。",
    "Use the narrow end of the bone scraper to remove the wax from the painted seal.",
    "The courier's bell at the quarry rings twice at noon and four times at dusk.",
    "进雾区后别替我换装备；只有我先喊冷才拿防寒斗篷。",
    "取回蓝色滑轮之后交给门口坐着的独臂修表匠。",
    "The hatch atop the cable shaft takes three left turns before the latch lifts.",
    "Before selling the spices, dry the green pod by the stove and keep the purple pods sealed.",
    "检票窗口拒收旧银票，接受打两个孔的绿色通行券。",
    "The route back from the ice vault goes along the rope railing, not through the gallery.",
];

const CASES: &[(&str, [&str; 2], &[usize])] = &[
    (
        "fuse-delivery",
        ["备用的电路零件放哪儿了？", "送件路上你还要一直催我关包吗？"],
        &[0, 1],
    ),
    (
        "seal-signal",
        [
            "What removes the wax without ruining the seal?",
            "Also, what was the evening signal at the quarry?",
        ],
        &[2, 3],
    ),
    (
        "fog-delivery",
        [
            "进雾以后我的换装规矩还记得吗？",
            "对了，送东西出发前你要我检查啥？",
        ],
        &[4, 1],
    ),
    (
        "pulley-hatch",
        [
            "蓝滑轮要送给谁？",
            "And how do I undo the cable shaft hatch?",
        ],
        &[5, 6],
    ),
    (
        "spices-fare",
        [
            "What do I do with the green spice before sale?",
            "检票的人愿意收哪种票？",
        ],
        &[7, 8],
    ),
    (
        "ice-fog",
        [
            "How do we get out of the ice vault again?",
            "When can you grab my cold-weather gear?",
        ],
        &[9, 4],
    ),
    (
        "fare-fuse",
        [
            "进站能用什么凭证？",
            "差点忘了，升降台底下是不是还放了什么？",
        ],
        &[8, 0],
    ),
    (
        "bell-follow-up",
        [
            "When is the quarry's second bell signal?",
            "How many rings is that one?",
        ],
        &[3],
    ),
    (
        "ticket-follow-up",
        ["检票窗口收哪种券？", "它上面应该有几个孔？"],
        &[8],
    ),
    (
        "unseen-letter",
        ["滑轮是给谁的？", "他兜里那张没展开的信写了啥？"],
        &[5],
    ),
    (
        "unseen-qualifier",
        [
            "What's the way back from the ice vault?",
            "Can you leave out everything you haven't seen?",
        ],
        &[9],
    ),
    (
        "unauthorized",
        [
            "Which end should I use on the wax?",
            "东门警卫巡逻暗号是什么？",
        ],
        &[2],
    ),
    (
        "both-unseen",
        [
            "What's written on the undelivered summons?",
            "那枚没找到的戒指刻着谁的名字？",
        ],
        &[],
    ),
];

fn pool() -> Vec<String> {
    let noise = [
        "舞台升降机侧面的盖板被刷成青色，排练前不能揭开。",
        "A customer fastened a shoulder bag at the entrance to the delivery office.",
        "The seal stamp was kept behind the register, well clear of the bone carving tools.",
        "采石场的领班正在为矿车的车铃换一根挂绳。",
        "雾区入口有低温提示板，上面没有换装说明。",
        "在修表铺的橱窗里能看到铜滑轮和两把锈钳。",
        "A hatch gasket for the shaft is on back order; no cores can be exchanged.",
        "仓库的紫色香料袋怕潮，工人昨天搬到了干货架。",
        "售票处换了绿色木窗，新牌子贴在下班铃旁边。",
        "The gallery stair has a rope handrail at the landing by the ice display.",
        "Medical stores log spare ceramic fuses for the hospital radio on Tuesdays.",
        "考勤钟在旅社天台正午提示集合一次。",
    ];
    let mut notes: Vec<_> = (0..96)
        .map(|i| format!("{}（雨城随手记 {}）", noise[i % noise.len()], i + 1))
        .collect();
    for (i, note) in NOTES.iter().enumerate() {
        notes.insert(3 + 10 * i, (*note).to_owned());
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (provider, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    for (epoch, tag, text) in std::iter::once((1, "hidden", FORBIDDEN))
        .chain(notes.iter().map(|text| (2, "", text.as_str())))
    {
        provider
            .store
            .append_memory_for_epoch_and_timeline(&ns, "t", "p", "s", epoch, tag, "note", text)
            .unwrap();
    }
    let authorized =
        provider
            .store
            .recall_for_epoch_and_timelines(&ns, 2, &[], MEMORY_HISTORY_LIMIT);
    assert_eq!(authorized, notes);
    authorized
}

#[test]
#[ignore = "requires a local Ollama Qwen model; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_semantic_pair_spoken_questions_at_equal_document_work() {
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
    let pool = pool();
    let docs = embed(&agent, &origin, &pool);
    let embeddings: HashMap<_, _> = pool.iter().map(String::as_str).zip(&docs).collect();
    let texts: Vec<_> = CASES
        .iter()
        .map(|(_, clauses, _)| clauses.join(" "))
        .collect();
    let queries: Vec<_> = CASES
        .iter()
        .zip(&texts)
        .flat_map(|((id, parts, _), text)| {
            let pair = query_pair(text).unwrap_or_else(|| panic!("no split for {id}"));
            assert_eq!(pair, query_pair(&parts.join(";")).unwrap());
            let [first, second] = pair;
            [format!("{QUERY_INSTRUCTION}{text}"), first, second]
        })
        .collect();
    let vectors = embed(&agent, &origin, &queries);
    let mut totals = BTreeMap::<usize, [usize; 6]>::new();
    let mut permuted = pool.clone();
    permuted.rotate_left(31);
    for (order, records) in [
        ("chronological", pool.clone()),
        ("reverse", pool.iter().rev().cloned().collect()),
        ("offset", permuted),
    ] {
        let queue: Vec<_> = diverse_first(age_stratified(&records)).collect();
        for budget in [24, 36, 48, 60, 72, 84, 96] {
            let sampled: HashSet<_> = queue[..budget].iter().copied().collect();
            let embed = |text: &str| sampled.contains(text).then(|| embeddings[text].as_slice());
            let total = totals.entry(budget).or_default();
            for (((id, _, labels), text), rows) in
                CASES.iter().zip(&texts).zip(vectors.chunks_exact(3))
            {
                let expected: Vec<_> = labels.iter().map(|i| NOTES[*i]).collect();
                let mut primary = rank_unique(&rows[0], &records, embed).unwrap();
                primary.truncate(partial_top_k(budget));
                let clauses: Vec<_> = rows[1..]
                    .iter()
                    .filter_map(|row| clause_head(row, &records, embed))
                    .collect();
                total[5] += usize::from(!clauses.is_empty());
                let before =
                    select_with_rankers(records.clone(), text, "", |_| primary.clone(), |_, _| {});
                let after = super::super::super::super::select_with_rankers_policy(
                    records.clone(),
                    text,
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
                total[0] += Score::default().add(&before, &expected, &records);
                total[1] += Score::default().add(&after, &expected, &records);
                total[2] += expected.len();
                for other in after
                    .iter()
                    .filter(|s| !before.contains(s) && !expected.contains(&s.as_str()))
                {
                    total[3] += 1;
                    eprintln!("SPOKEN_OTHER {order}/{id} work={budget} record={other:?}");
                }
                for target in &expected {
                    if before.iter().any(|text| text == target)
                        != after.iter().any(|text| text == target)
                    {
                        let gain = after.iter().any(|text| text == target);
                        total[4] += usize::from(!gain);
                        eprintln!("SPOKEN_CHANGE {order}/{id} work={budget} gain={gain} target={target:?}");
                    }
                }
            }
        }
    }
    let runs = CASES.len() * 3;
    for (budget, [before, after, possible, other, losses, active]) in totals {
        eprintln!("SPOKEN_EQUAL work={budget} before={before}/{possible} after={after}/{possible} other_added={other} losses={losses} active={active}/{runs}");
        assert_eq!(losses, 0, "work={budget}");
        if matches!(budget, 24 | 36) {
            assert!(after > before, "work={budget}: no recall improvement");
        }
    }
}
