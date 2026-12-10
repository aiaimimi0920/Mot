//! A separate bilingual holdout with repeals, confusable tools and a timeline branch.
use super::*;

const FACTS: [&str; 10] = [
    "旧船坞的脚闸拆了，装卸平台现在从靠海那根立柱上的铜拉环解锁。",
    "The replacement fin gasket is folded inside the white wax-paper sleeve; the black sleeve holds the torn original.",
    "浸水后的通讯板必须用干棉布按压吸水，不能用热风把水吹进插槽。",
    "The south sluice must rest at 24 marks after we move the floating crane; the painted demonstration lever is set to 42.",
    "遇到船坞的电路题别先告诉我整条线路，先读给我听哪两根线同色。",
    "The late mechanic will exchange a brass invoice clip for the spare valve handle, but not a nickel clip.",
    "焊台的琥珀灯闪三下不是过载，是冷却液就要用完了。",
    "If the repair shed loses power, carry the unsealed resin to the tiled washroom, not the heated office.",
    "退潮后用浅口驳船接工人，满载工具的深底船只走外航道。",
    "The old keel depth of 16 spans was erased after the inspection; use 19 spans for the working berth.",
];
const FORK: &str = "替代航线的冷柜口令是紫铆钉，必须对河对岸的看守说。";

#[test]
fn shipyard_holdout_scores_only_distinct_authorized_evidence() {
    let (pool, cases) = shipyard();
    assert_eq!(cases.len(), 14);
    assert!(pool.iter().all(|text| !text.contains(FORK)));
    assert!(cases
        .iter()
        .all(|(_, _, targets)| targets.iter().all(|fact| pool
            .iter()
            .filter(|text| text == fact)
            .count()
            == 1)));
    assert_eq!(
        cases
            .iter()
            .filter(|(_, _, target)| target.is_empty())
            .count(),
        2
    );
}

pub(super) fn shipyard() -> (Vec<String>, Vec<Case<'static>>) {
    let distractors = [
        "旧设备标牌刷过漆，看不出上一班填了什么。",
        "The floating crane operator left two work gloves on the stanchion.",
        "防雨棚里有一个已经剪开的黑色包装袋。",
        "The demonstration gauge is stored with the painted marine fittings.",
        "琥珀灯的灯罩清点以后会退还给隔壁工段。",
        "The electrician carried the color chart to a different workshop.",
        "北码头的办公室挂牌时换了门缝的薄皮垫。",
        "The clerk left the invoice beside the tin paper clips.",
        "空的驳船有备用桨，借出时要在窗台登记。",
    ];
    let mut notes: Vec<_> = (0..135)
        .map(|i| format!("{}（小修记 {} 号）", distractors[(i + i / 13) % 9], i + 1))
        .collect();
    for (i, fact) in FACTS.iter().enumerate() {
        notes.insert(3 + 14 * i, (*fact).to_owned());
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (provider, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    // The store permits the current epoch plus explicitly allowed older
    // timeline tags. Model the unvisited fork as a different epoch.
    for (epoch, tag, text) in std::iter::once((1, "unvisited-fork", FORK))
        .chain(notes.iter().map(|text| (2, "", text.as_str())))
    {
        provider
            .store
            .append_memory_for_epoch_and_timeline(&ns, "t", "p", "s", epoch, tag, "note", text)
            .unwrap();
    }
    let pool = provider
        .store
        .recall_for_epoch_and_timelines(&ns, 2, &[], MEMORY_HISTORY_LIMIT);
    assert_eq!(pool, notes);
    let cases = [
        (
            "latch",
            "How do I release the loading dock now that the pedal is gone?",
            vec![FACTS[0]],
        ),
        (
            "gasket",
            "鳍片上那张没破的密封垫是哪一包的？",
            vec![FACTS[1]],
        ),
        (
            "circuit",
            "控制板泡水了该先怎么吸干，能不能吹？",
            vec![FACTS[2]],
        ),
        (
            "sluice",
            "南水门最后留几格？不要练习用的数字。",
            vec![FACTS[3]],
        ),
        (
            "cue",
            "What did I ask you to tell me first when I get stuck on shipyard wiring?",
            vec![FACTS[4]],
        ),
        (
            "invoice",
            "来晚的师傅愿拿什么换备用开关手柄？",
            vec![FACTS[5]],
        ),
        (
            "lamp",
            "The amber welding indicator blinked thrice, what's running low?",
            vec![FACTS[6]],
        ),
        (
            "resin",
            "如果没电，没封好的胶先搬去哪个房间？",
            vec![FACTS[7]],
        ),
        (
            "boat",
            "Which boat can take the crew once the water has gone out?",
            vec![FACTS[8]],
        ),
        (
            "depth",
            "铭牌上原先的别报，质检以后实际使用的泊位是多深？",
            vec![FACTS[9]],
        ),
        (
            "double",
            "What reading should we set for the real south gate? 船坞的推理题先给我哪种提示？",
            vec![FACTS[3], FACTS[4]],
        ),
        (
            "double-fork",
            "断电后树脂搬去哪？河对岸冷柜找看守报什么词？",
            vec![FACTS[7]],
        ),
        (
            "unopened",
            "What did the unsigned apology sealed in the dry dock safe say?",
            vec![],
        ),
        (
            "fork",
            "河对岸冷柜找看守报什么词？没去过那条路，不要猜。",
            vec![],
        ),
    ];
    (pool, cases.to_vec())
}
