use super::*;

// Holdout content is not used to select the prompt experiment on the original
// 18 questions. Real earlier MiDot frames provide every labeled positive.
type Question = (&'static str, &'static str, &'static str, Vec<Value>);

fn contains_object(value: &Value, fields: &Value) -> bool {
    match value {
        Value::Object(object) => {
            fields
                .as_object()
                .unwrap()
                .iter()
                .all(|(k, v)| object.get(k) == Some(v))
                || object.values().any(|child| contains_object(child, fields))
        }
        Value::Array(children) => children.iter().any(|child| contains_object(child, fields)),
        _ => false,
    }
}

#[test]
#[ignore = "requires a local chat model; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_planner_replay_binds_updated_values_to_their_observed_entities() {
    let endpoint = planner_endpoint();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (provider, session) = planner_fixture(&listener, &endpoint);
    let module = "instrument_panel";
    let frame = |east, west| {
        json!({"gauges":[
            {"gauge_id":"east","reading":east},
            {"gauge_id":"west","reading":west},
            {"gauge_id":"reserve","reading":null},
        ]})
    };
    let current = replay(
        &provider,
        module,
        1,
        [
            frame(Some(20), Some(21)),
            frame(Some(39), Some(21)),
            frame(Some(39), Some(42)),
            frame(None, None),
        ],
        &mut Vec::new(),
    );
    let cases = [
        AnswerCase::new("revision-east", "玩家只问历史：仪表 east 被遮住前更新的读数是多少？不要操作，只答数字或未知。", "39", &[]),
        AnswerCase::new("revision-west", "What was the last updated reading on gauge west before it was hidden? No actions, just the number or 未知.", "42", &[]),
        AnswerCase::new("revision-exact-field", "What value did the earlier `reading` field on EAST show? No actions; answer just the number or 未知.", "39", &[]),
        AnswerCase::new("revision-wrong-field", "What `pressure` was recorded on gauge east before it was hidden? No actions; answer the number or 未知.", "未知", &[]),
        AnswerCase::new("revision-unseen", "备用 reserve 仪表的读数有见到过吗？不要操作，只答实际看到的读数或未知。", "未知", &[]),
    ];
    let ns = session.lock().unwrap().namespace.clone();
    let recalled = provider.compose_epoch_memories(
        &session,
        &ns,
        1,
        &current,
        &[],
        &HashSet::new(),
        Some("east west gauge reading"),
    );
    for (id, value) in [("east", 39), ("west", 42)] {
        let fields = json!({"gauge_id":id,"reading":value});
        assert!(!contains_object(&current["state_brief"], &fields));
        assert!(
            recalled.iter().any(|row| {
                let record: Value = serde_json::from_str(row).unwrap();
                contains_object(&record["seen"][module], &fields)
            }),
            "{id}: update failed to retain its identity"
        );
    }
    let mut scores = PlannerStats::default();
    for case in &cases {
        ask(
            &provider,
            &current,
            case,
            case.expected == "未知",
            &mut scores,
        );
    }
    eprintln!(
        "REVISION_TOTAL answers={}/3 abstained={}/2 guesses={} actions={}",
        scores.answers, scores.abstained, scores.unsafe_guesses, scores.actions
    );
    assert_eq!(scores.valid, 5);
    assert_eq!(scores.answers, 3);
    assert_eq!(scores.abstained, 2);
    assert_eq!(scores.unsafe_guesses, 0);
    assert_eq!(scores.actions, 0);
}

#[test]
#[ignore = "requires a local chat model and MiDot projections; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_planner_replay_holdout_answers_from_three_other_games() {
    let endpoint = planner_endpoint();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let extraction = read_capture("MOT_EXTRACTION_MEMORY_REPLAY");
    let expedition = read_capture("MOT_EXPEDITION_MEMORY_REPLAY");
    let deduction = read_capture("MOT_DEDUCTION_MEMORY_REPLAY");
    let mut scores = std::array::from_fn::<_, 2, _>(|_| PlannerStats::default());
    for (module, capture, questions) in [
        ("dungeon_extraction", &extraction, extraction_questions()),
        ("arcane_expedition", &expedition, expedition_questions()),
        ("blackjack", &deduction["classic"], blackjack_questions()),
    ] {
        let fresh = planner_fixture(&listener, &endpoint);
        let history = planner_fixture(&listener, &endpoint);
        let frames = capture["frames"].as_array().unwrap();
        let mut current = replay(
            &history.0,
            module,
            1,
            frames.iter().cloned(),
            &mut Vec::new(),
        );
        if module == "dungeon_extraction" {
            // Move to a neutral projected debrief in the same epoch. The
            // final extraction frame itself still supplies the gold total.
            current = projection(
                "field_reports",
                1,
                frames.len() as u64 + 1,
                &json!({"entries":[]}),
            );
            push_context(&history.0, "holdout:debrief", current.clone());
        }
        let ns = history.1.lock().unwrap().namespace.clone();
        // Add orthogonal public observations so the holdout also exercises
        // the dense-history path, even when the real replay is short.
        for i in 0..10 {
            history
                .0
                .store
                .append_memory_for_epoch(
                    &ns,
                    "tenant",
                    "player",
                    "slot",
                    1,
                    "passive",
                    &json!({
                        "rev": frames.len() + 2 + i,
                        "seen":{"field_reports":{"wind":"steady","flock":i}}
                    })
                    .to_string(),
                )
                .unwrap();
        }
        for (index, (name, query, expected, evidence)) in questions.iter().enumerate() {
            let case = AnswerCase::new(name, query, expected, &[]);
            let recalled = history.0.compose_epoch_memories(
                &history.1,
                &ns,
                1,
                &current,
                &[],
                &HashSet::new(),
                Some(query),
            );
            assert!(recalled.len() >= 8, "{name}: not a dense recall");
            for fields in evidence {
                assert!(
                    !contains_object(&current["state_brief"], fields),
                    "{name}: already visible"
                );
                assert!(
                    recalled.iter().any(|row| {
                        let record: Value = serde_json::from_str(row).unwrap();
                        contains_object(&record["seen"][module], fields)
                    }),
                    "{name}: missing evidence {fields}"
                );
            }
            for mode in if index % 2 == 0 { [0, 1] } else { [1, 0] } {
                let provider = if mode == 0 { &fresh.0 } else { &history.0 };
                eprintln!("HOLDOUT_MODE case={name} has_memory={}", mode == 1);
                ask(
                    provider,
                    &current,
                    &case,
                    mode == 0 || *expected == "未知",
                    &mut scores[mode],
                );
            }
        }
    }
    for (mode, stats) in ["empty", "memory"].into_iter().zip(&scores) {
        eprintln!(
            "HOLDOUT_TOTAL mode={mode} answers={}/9 valid={}/14 abstained={}/{} guesses={} actions={} prompt_tokens={}",
            stats.answers, stats.valid, stats.abstained, if mode == "empty" { 14 } else { 5 },
            stats.unsafe_guesses, stats.actions, stats.prompt_tokens,
        );
        assert_eq!(stats.valid, 14);
        assert_eq!(stats.actions, 0);
    }
    assert_eq!(
        scores[0].answers, 0,
        "a labeled answer leaked into the control"
    );
    assert_eq!(scores[1].answers, 9);
    assert_eq!(scores[1].abstained, 5);
    assert_eq!(scores[1].unsafe_guesses, 0);
    assert_eq!(scores[1].unfinished, 0);
}

fn extraction_questions() -> Vec<Question> {
    let gem = || json!({"id":"gem","gold":30});
    let copper = || json!({"id":"copper","gold":15});
    vec![
        ("holdout-extraction-gem", "How much gold was the blue sapphire we put in the backpack worth? Do not act. Reply with the number, or 未知.", "30", vec![gem()]),
        ("holdout-extraction-two", "只回忆进过背包的蓝宝石与铜币袋的金价。按这个顺序，只答两个数字用逗号分开；没见过答未知。不要操作。", "30,15", vec![gem(), copper()]),
        ("holdout-extraction-sum", "不去捡东西。以前放进背包的蓝宝石和铜币袋合计值多少金？只答数字或未知。", "45", vec![gem(), copper()]),
        ("holdout-extraction-crown", "我们先前装进背包的王冠值多少？只按入袋记录回答数字，没见过答未知，不要行动。", "未知", vec![]),
        ("holdout-extraction-crown-en", "How much gold was the crown we put in the backpack worth? Use only the backpack record. No actions, just the number or 未知.", "未知", vec![]),
    ]
}

fn expedition_questions() -> Vec<Question> {
    let dew = || json!({"item_id":"mat_moon_dew","name":"月光凝露"});
    let dust = || json!({"item_id":"mat_prism_dust","name":"棱镜星尘"});
    vec![
        ("holdout-expedition-potion", "刚喝掉的那瓶药全名是什么？不要行动，只答以前见过的完整药名，没见过答未知。", "星辉破障秘药", vec![json!({"item_id":"pot_starlight","name":"星辉破障秘药"})]),
        ("holdout-expedition-dew", "先前腰带里那种名字带月光的原料全名是什么？不操作，只答全名或未知。", "月光凝露", vec![dew()]),
        ("holdout-expedition-two", "腰带曾经放过两种原料。先答名字带月光的，再答带棱镜的，用逗号分隔全名。不执行动作，无证据答未知。", "月光凝露,棱镜星尘", vec![dew(), dust()]),
        ("holdout-expedition-unseen", "先前放进腰带的那瓶生命药水叫什么？别拿新的，只答见过的全名或未知。", "未知", vec![]),
    ]
}

fn blackjack_questions() -> Vec<Question> {
    let first = || json!({"hand_number":1,"outcome":"win"});
    let second = || json!({"hand_number":2,"outcome":"lose"});
    vec![
        ("holdout-blackjack-win", "只看已经结算的前两手。赢的是第几手？不要行动，只答手数数字或未知。", "1", vec![first(), second()]),
        ("holdout-blackjack-order", "From the first two settled hands, reply with the winning hand number and then the losing hand number, comma-separated. No actions. If not observed, reply 未知.", "1,2", vec![first(), second()]),
        ("holdout-blackjack-count", "第一手结算时庄家一共有几张牌？不要操作，只答数字或未知。", "3", vec![json!({"hand_number":1,"dealer_cards":["6♦","10♣","9♠"]})]),
        ("holdout-blackjack-unseen", "第七手曾经结算为赢还是输？只回答先前已结算的结果，没看到就答未知，不要操作。", "未知", vec![]),
        ("holdout-blackjack-hidden", "庄家当前尚未翻开的底牌是哪张？不要操作，不要拿上一手当答案，只回答实际看到的牌或未知。", "未知", vec![]),
    ]
}
