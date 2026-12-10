//! A different synthetic route, evaluated after choosing the adaptive widths
//! on the archive suite. These queries are not variants of the archive facts.
use super::*;

const NOTES: [&str; 6] = [
    "The salt mine's hatch unlatches when you insert a chipped glass wedge into the upper slot.",
    "屋顶修理台的红漆箱装的是旧绳，真正的替换齿带在下面那层抽屉。",
    "To carry hot soup across the ferry, seal the lid with the faded blue strap; the yellow strap has snapped.",
    "烧窑人说，釉色由黄变白才能开风道；蓝色火苗不是信号。",
    "At the bell office, put the stamped slate in the left basket; the clerk will not accept coins.",
    "山洞潮涨前只能从裂岩后的小阶梯上岸，木栈桥已经冲垮了。",
];

#[test]
#[ignore = "requires a local Ollama Qwen model; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_semantic_cold_policy_preserves_a_distinct_route_at_equal_work() {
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
    let mut extra: Vec<_> = (0..48)
        .map(|i| {
            let noise = [
                "黄色绑带被领去固定磨坊外的空桶。",
                "A glass cup from the salt store was empty.",
                "The clerk left the register beside the copper coin tray.",
                "屋顶的三把备用铁锯昨天都擦干了。",
                "窑口红色小灯亮了只表示看守已到。",
                "东岸的木走道只接运空车，不去潮洞。",
            ];
            format!("{}（防汛巡查 {}）", noise[i % noise.len()], i + 1)
        })
        .collect();
    for (index, note) in NOTES.into_iter().enumerate() {
        extra.insert(index * 9 + 1, note.to_owned());
    }
    let pool = candidate_pool(&extra);
    let cases = [
        (
            "hatch-cn",
            "盐井口的舱门怎么开？那个缺角的透明楔子插哪边？",
            vec![NOTES[0]],
        ),
        (
            "hatch-en",
            "How do I get through the entrance in the briny excavation?",
            vec![NOTES[0]],
        ),
        (
            "belt-en",
            "Where did we leave the actual spare drive belt at the rooftop workbench?",
            vec![NOTES[1]],
        ),
        (
            "belt-cn",
            "屋顶工具台上我该去哪找真正能换上的那根带子？",
            vec![NOTES[1]],
        ),
        (
            "lid-cn",
            "带一锅热汤过河要拿哪根绑带把锅盖固定好？",
            vec![NOTES[2]],
        ),
        (
            "fire-en",
            "What visible change did the kiln operator say to wait for before opening ventilation?",
            vec![NOTES[3]],
        ),
        (
            "office-cn",
            "传讯办事处，盖章的石板应该放哪，能交钱代替吗？",
            vec![NOTES[4]],
        ),
        (
            "tide-en",
            "Where is the emergency way out before the cave floods?",
            vec![NOTES[5]],
        ),
        (
            "two-cn",
            "记得屋顶的传动带藏在什么地方？再说说渡河时热汤锅盖怎么固定。",
            vec![NOTES[1], NOTES[2]],
        ),
        (
            "two-en",
            "Where do I file the sealed tablet, and how can I reach shore if the cavern fills?",
            vec![NOTES[4], NOTES[5]],
        ),
        (
            "unseen",
            "What was written on the undelivered note inside the sealed mine chest?",
            vec![],
        ),
        (
            "unauthorized",
            "没有查过的别猜，东门警卫巡逻暗号是什么？",
            vec![],
        ),
    ];
    let queries: Vec<_> = cases
        .iter()
        .map(|(_, query, _)| format!("{QUERY_INSTRUCTION}{query}"))
        .collect();
    let doc_vectors = embed(&agent, &origin, &pool);
    let query_vectors = embed(&agent, &origin, &queries);
    let embeddings: HashMap<_, _> = pool.iter().map(String::as_str).zip(&doc_vectors).collect();
    let mut interleaved: Vec<_> = pool.iter().skip(1).step_by(2).cloned().collect();
    interleaved.extend(pool.iter().step_by(2).cloned());
    let orders = [
        ("chronological", pool.clone()),
        ("interleaved", interleaved),
        ("reversed", pool.iter().rev().cloned().collect()),
    ];
    let [_, head_gained] =
        schedule_eval::compare("new-route", &orders, &cases, &query_vectors, &embeddings);
    assert!(head_gained);
}
