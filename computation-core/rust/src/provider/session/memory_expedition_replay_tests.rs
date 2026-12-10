use super::*;

fn belt_facts(memories: &[String]) -> BTreeSet<(String, String, String)> {
    let mut out = BTreeSet::new();
    for record in memories {
        let record: Value = serde_json::from_str(record).unwrap();
        if let Some(items) = record["seen"]["arcane_expedition"]["belt_items"].as_array() {
            for item in items {
                out.insert((
                    item["item_id"].as_str().unwrap().to_owned(),
                    item["name"].as_str().unwrap().to_owned(),
                    item["grants_effect"].as_str().unwrap().to_owned(),
                ));
            }
        }
    }
    out
}

#[test]
#[ignore = "requires local MiDot replay; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_expedition_game_replay_recalls_consumed_visible_items() {
    let replay = read_capture("MOT_EXPEDITION_MEMORY_REPLAY");
    let frames = replay["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 6);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (provider, session) = fixture(&listener);
    let namespace = session.lock().unwrap().namespace.clone();
    let module = "arcane_expedition";
    let known = BTreeSet::from([
        (
            "mat_moon_dew".to_owned(),
            "月光凝露".to_owned(),
            "".to_owned(),
        ),
        (
            "mat_prism_dust".to_owned(),
            "棱镜星尘".to_owned(),
            "".to_owned(),
        ),
        (
            "pot_starlight".to_owned(),
            "星辉破障秘药".to_owned(),
            "星辉破障".to_owned(),
        ),
    ]);
    let mut current = Value::Null;
    for (index, snapshot) in frames.iter().enumerate() {
        current = projection(module, 1, index as u64 + 1, snapshot);
        push_context(&provider, &format!("expedition:{index}"), current.clone());
    }
    assert!(current["state_brief"][module]["belt_items"]
        .as_array()
        .unwrap()
        .is_empty());
    let cases: &[(&str, &[&str])] = &[
        ("刚才取出来的第一个素材叫什么？", &["mat_moon_dew"]),
        ("第二件拿的是什么？", &["mat_prism_dust"]),
        (
            "我先后用掉了哪两种材料？",
            &["mat_moon_dew", "mat_prism_dust"],
        ),
        ("炼出来的药叫什么？", &["pot_starlight"]),
        ("刚喝的那瓶具体有什么效果？", &["pot_starlight"]),
        ("Which potion did I brew?", &["pot_starlight"]),
        (
            "把刚才见过的原料和成品分别列一下",
            &["mat_moon_dew", "mat_prism_dust", "pot_starlight"],
        ),
        ("左边仓库还有多少古龙逆鳞？只能用你见过的", &[]),
    ];
    let mut expected = 0;
    let mut hits = 0;
    let mut zero = 0;
    for &(query, ids) in cases {
        let actual = belt_facts(&provider.compose_epoch_memories(
            &session,
            &namespace,
            1,
            &current,
            &[],
            &HashSet::new(),
            Some(query),
        ));
        let matched = actual
            .iter()
            .filter(|(id, _, _)| ids.contains(&id.as_str()))
            .count();
        expected += ids.len();
        hits += matched;
        zero += usize::from(!ids.is_empty() && matched == 0);
        assert!(actual.is_subset(&known), "Unexpected evidence: {actual:?}");
        eprintln!("EXPEDITION_MEMORY_CASE {query} hit={matched}/{}", ids.len());
    }
    let reset = projection(module, 2, 1, &replay["reset"]);
    push_context(&provider, "expedition:reset", reset.clone());
    assert!(belt_facts(&provider.compose_epoch_memories(
        &session,
        &namespace,
        2,
        &reset,
        &[],
        &HashSet::new(),
        Some("以前喝的药现在还记得吗？"),
    ))
    .is_empty());
    eprintln!("EXPEDITION_MEMORY_TOTAL recall={hits}/{expected} zero={zero} forbidden=0");
    assert_eq!(hits, expected);
    let stored = provider
        .store
        .recall_for_epoch_and_timelines(&namespace, 1, &[], 96);
    assert_eq!(belt_facts(&stored), known);
}

#[test]
#[ignore = "requires local MiDot replay; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_expedition_game_replay_recalls_named_items_amid_repeated_mentions() {
    let replay = read_capture("MOT_EXPEDITION_MEMORY_REPLAY");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (provider, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let frames = replay["frames"].as_array().unwrap();
    let mut revision = 0;
    let mut push = |part, state: &Value| {
        revision += 1;
        let current = projection(part, 1, revision, state);
        push_context(
            &provider,
            &format!("name-pressure:{revision}"),
            current.clone(),
        );
        current
    };
    for frame in frames {
        push("arcane_expedition", frame);
    }

    // Recorded positives still come from the game. A later board repeats the
    // exact labels in public notices but doesn't observe those items on itself.
    for i in 0..36 {
        push(
            "notice_board",
            &json!({"entries":[{"notice_id":i,
            "paper":"月光凝露 棱镜星尘 星辉破障秘药 mat_moon_dew mat_prism_dust pot_starlight",
            "placement":i}]}),
        );
    }
    let mut current = Value::Null;
    for i in 36..64 {
        current = push(
            "notice_board",
            &json!({"entries":[{"notice_id":i,"placement":i}]}),
        );
    }
    let known = belt_facts(
        &provider
            .store
            .recall_for_epoch(&ns, 1, MEMORY_HISTORY_LIMIT),
    );
    assert_eq!(known.len(), 3);
    assert!(session
        .lock()
        .unwrap()
        .epoch_observations
        .iter()
        .all(|record| record["seen"]["arcane_expedition"].is_null()));
    let cases: &[(&str, &[&str])] = &[
        ("以前腰带里的月光凝露，你记得吗？", &["mat_moon_dew"]),
        ("请回想原来见过的棱镜星尘。", &["mat_prism_dust"]),
        ("先前腰带里的星辉破障秘药是什么效果？", &["pot_starlight"]),
        (
            "之前腰带实际见过月光凝露和棱镜星尘吗？",
            &["mat_moon_dew", "mat_prism_dust"],
        ),
        (
            "Was pot_starlight in our old belt inventory?",
            &["pot_starlight"],
        ),
        (
            "Did we observe mat_prism_dust in our belt or merely see its name?",
            &["mat_prism_dust"],
        ),
        ("腰带里是否看见过月光凝露之外的银叶膏？", &[]),
        ("Did we carry pot_starlight_extra in the belt?", &[]),
    ];
    let mut hits = 0;
    let mut expected = 0;
    for &(query, ids) in cases {
        let actual = belt_facts(&provider.compose_epoch_memories(
            &session,
            &ns,
            1,
            &current,
            &[],
            &HashSet::new(),
            Some(query),
        ));
        let matched = actual
            .iter()
            .filter(|(id, _, _)| ids.contains(&id.as_str()))
            .count();
        assert!(
            actual.is_subset(&known),
            "Unexpected evidence: {query} {actual:?}"
        );
        eprintln!(
            "EXPEDITION_NAME_CASE {query} hit={matched}/{} returned={}",
            ids.len(),
            actual.len()
        );
        hits += matched;
        expected += ids.len();
    }
    eprintln!("EXPEDITION_NAME_TOTAL recall={hits}/{expected} forbidden=0");
    assert_eq!(hits, expected);
}
