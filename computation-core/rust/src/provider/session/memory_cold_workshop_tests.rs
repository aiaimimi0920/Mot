//! Held-out history with both repetitive logs and safety-relevant numeric variants.
use super::*;
use crate::provider::memory_remote::query_pair;

const FACTS: [&str; 10] = [
    "I asked the companion to turn off spoken tips when streaming but to keep the warning ping.",
    "从车间离开前，把没用完的焊丝装回蓝色防潮盒，不要放工具车上。",
    "During calibration the north chamber must read 18 kPa before the latch will release.",
    "During calibration the south chamber must read 28 kPa before the latch will release.",
    "The spare hand crank is behind the oil drums; the one on the wall is attached to the lift.",
    "停电后不要重启中控。把冷却水切到旁路，等黄色浮标露出水面再合闸。",
    "At the end of the shift give the cracked badge back to the foreman with the striped scarf.",
    "开工作台时我希望你先念一遍材料，不要自动确认消耗。",
    "The practice chamber must read 38 kPa before the latch demonstration starts.",
    "本周下行货梯过检日期是 17 日；备用手摇升降架是 19 日。",
];

#[test]
#[ignore = "requires a local Ollama Qwen model; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_semantic_cold_workshop_holds_out_numeric_variants_and_player_preferences() {
    let address: std::net::SocketAddrV4 = std::env::var("MOT_EVAL_OLLAMA_ADDRESS")
        .expect("MOT_EVAL_OLLAMA_ADDRESS not set")
        .parse()
        .unwrap();
    assert!(address.ip().is_loopback() && address.port() != 0);
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .try_proxy_from_env(false)
        .build();
    let origin = format!("http://{address}");
    let notes = [
        "Maintenance signed off on a warning ping from the freight line.",
        "油桶旁粘着一张手摇升降架外壳的清洁单。",
        "The training panel next to the latch has a new sticker.",
        "旧仓库控制浮标上的黄色漆已经补齐。",
        "Supply says the striped scarf sits in a locker near the oil drums.",
        "领焊丝的人要把领料单放到工具车顶层。",
        "The nightly calibration routine now takes two minutes longer.",
        "工作台的演示教程支持朗读整张菜单。",
        "安全巡检要把剪开的标牌送去物料回收处。",
        "The blue box in the canteen contains paper towels.",
    ];
    let mut history: Vec<_> = (0..103)
        .map(|i| match i % 9 {
            0 => format!("换班后核对了第 {} 组进场证，反馈给安监园区。", i + 1),
            1 => format!(
                "Pump {} delivered {} liters in the pressure test.",
                i + 1,
                i + 16
            ),
            _ => format!(
                "{}（车间维护 {}）",
                notes[(i * 13 + i / 9) % notes.len()],
                i + 1
            ),
        })
        .collect();
    for (index, fact) in FACTS.into_iter().enumerate() {
        history.insert(4 + index * 10, fact.into());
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
        ("stream", "我直播的时候，哪种提示应该留着？", vec![FACTS[0]]),
        (
            "wire",
            "Where did we agree to store leftover solder?",
            vec![FACTS[1]],
        ),
        (
            "north",
            "How much pressure opens the north chamber?",
            vec![FACTS[2]],
        ),
        ("south", "南边那边的舱要读到多少才会开闩？", vec![FACTS[3]]),
        (
            "crank",
            "升降机坏了，那把备用摇把放哪儿了？",
            vec![FACTS[4]],
        ),
        (
            "power",
            "What did we do to get power back without rebooting?",
            vec![FACTS[5]],
        ),
        ("badge", "那张裂了的证交给谁？", vec![FACTS[6]]),
        (
            "craft",
            "How do I want you to help me before confirming crafting costs?",
            vec![FACTS[7]],
        ),
        (
            "training",
            "What is the pressure for the practice demonstration?",
            vec![FACTS[8]],
        ),
        ("dates", "手摇架和下行梯本周各哪天过检？", vec![FACTS[9]]),
        (
            "pair",
            "When can I open the north chamber; 那把备用的摇把在哪儿？",
            vec![FACTS[2], FACTS[4]],
        ),
        (
            "preferences",
            "直播提醒怎么设；开工作台前我请你做什么？",
            vec![FACTS[0], FACTS[7]],
        ),
        ("unknown", "检验员的备用联系电话是多少？", vec![]),
        ("hidden", "东门警卫巡逻暗号是什么？", vec![]),
    ];
    let mut queries = Vec::new();
    for (_, query, _) in &cases {
        queries.push(format!("{QUERY_INSTRUCTION}{query}"));
        queries.extend(query_pair(query).unwrap_or_else(|| {
            let same = format!("{QUERY_INSTRUCTION}{query}");
            [same.clone(), same]
        }));
    }
    let rows = embed(&agent, &origin, &queries);
    let primary: Vec<_> = rows.iter().step_by(3).cloned().collect();
    let clauses: Vec<_> = rows
        .chunks_exact(3)
        .zip(&cases)
        .map(|(rows, (_, query, _))| query_pair(query).map(|_| [rows[1].clone(), rows[2].clone()]))
        .collect();
    let vectors = embed(&agent, &origin, &pool);
    let embeddings: HashMap<_, _> = pool.iter().map(String::as_str).zip(&vectors).collect();
    let orders = [
        ("chronological", pool.clone()),
        (
            "scattered",
            (0..pool.len())
                .map(|i| pool[(i * 37 + 17) % pool.len()].clone())
                .collect(),
        ),
        ("reversed", pool.iter().rev().cloned().collect()),
    ];
    assert!(priority_eval::compare(
        "workshop",
        &orders,
        &cases,
        &primary,
        &embeddings,
        Some(&clauses),
    ));
}
