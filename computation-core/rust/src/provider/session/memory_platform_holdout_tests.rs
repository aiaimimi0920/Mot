//! Held-out companion preferences and railway-side quest observations.
use super::*;

const FACTS: [&str; 8] = [
    "我玩竞速前会关掉震动，但滴答倒计时要留着。这个偏好之后开新车也一样。",
    "The night platform is reached via the freight elevator after the ticket hall closes.",
    "旧信号机卡在红灯不是故障；先让装煤的车厢过完，才可以扳道岔。",
    "I asked the companion not to spoil puzzle solutions: offer one nudge at a time, and wait.",
    "餐车补货时要把空茶罐退回检票亭；柜台只收完整餐盒。",
    "The rescued cat wears a green collar. We put it in the warm compartment behind the baggage racks.",
    "调度员只在第三声铃响后接电话；过早拨通只会听到录音。",
    "The broken lift's temporary bypass was a ladder in the maintenance shed, not the public staircase.",
];

fn authorized_platform(history: Vec<String>) -> Vec<String> {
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
    pool
}

#[test]
#[ignore = "requires a local Ollama Qwen model; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_semantic_platform_holdout_checks_preferences_and_railway_observations() {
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
    let noise = [
        "The public staircase had another inspection after the lift broke.",
        "倒计时铃声响起前，餐车广播请旅客关闭扬声器。",
        "The ticket hall will sell a return ticket when the freight elevator reopens.",
        "检票亭横幅说餐盒请在站口分类投放。",
        "You can read the solution for the training puzzle on the main menu.",
        "道岔旁的红灯维修说明写着不要在轨道附近停留。",
        "A stray with a red collar was seen by the ticket hall, but we didn't approach it.",
        "调度室把外卖预订铃换成了新款。",
    ];
    let mut pool: Vec<_> = (0..96)
        .map(|i| format!("{}（站务记录 {}）", noise[i % noise.len()], i + 1))
        .collect();
    for (i, fact) in FACTS.into_iter().enumerate() {
        pool.insert(i * 12 + 3, fact.to_owned());
    }
    let pool = authorized_platform(pool);
    let cases = [
        ("haptics", "When I get into a different vehicle, which feedback should stay enabled?", vec![FACTS[0]]),
        ("after-hours", "售票处关门以后，我们从哪儿能去夜间的站台？", vec![FACTS[1]]),
        ("signal", "What has to go by before we can change tracks?", vec![FACTS[2]]),
        ("nudge", "我又被谜题卡住了。记得我说过应该用什么方式帮我吗？", vec![FACTS[3]]),
        ("return", "Where do the empty tins go when the dining car restocks?", vec![FACTS[4]]),
        ("cat", "我们救下来的那只猫最后安顿在车上哪个位置？", vec![FACTS[5]]),
        ("dispatcher", "How do I reach a live dispatcher rather than the recording?", vec![FACTS[6]]),
        ("bypass", "公共楼梯走不通，之前说过的升降机备用通道在哪里？", vec![FACTS[7]]),
        ("two-preferences", "How do I want you to help with puzzles, and what vibration setting do I prefer when racing?", vec![FACTS[3], FACTS[0]]),
        ("two-routes", "去夜间站台用什么？另外，坏掉的升降机有什么临时绕行办法？", vec![FACTS[1], FACTS[7]]),
        ("missing", "How many coins did the cat's original owner promise as a reward?", vec![]),
        ("unauthorized", "没有查过的别猜，东门警卫巡逻暗号是什么？", vec![]),
    ];
    let queries: Vec<_> = cases
        .iter()
        .map(|(_, query, _)| format!("{QUERY_INSTRUCTION}{query}"))
        .collect();
    let vectors = embed(&agent, &origin, &pool);
    let query_vectors = embed(&agent, &origin, &queries);
    let embeddings: HashMap<_, _> = pool.iter().map(String::as_str).zip(&vectors).collect();
    let mut rotated = pool.clone();
    rotated.rotate_left(37);
    let orders = [
        ("chronological", pool.clone()),
        ("rotated", rotated),
        ("reversed", pool.iter().rev().cloned().collect()),
    ];
    let [_, head_gained] =
        schedule_eval::compare("platform", &orders, &cases, &query_vectors, &embeddings);
    assert!(head_gained);
}
