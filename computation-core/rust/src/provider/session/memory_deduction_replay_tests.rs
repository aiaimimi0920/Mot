use super::*;
use std::collections::BTreeMap;

const CASES_CLASSIC: &[(&str, &[u64])] = &[
    ("上一把庄家亮开后是哪几张，结果赢还是输？", &[2]),
    ("第一局开牌后庄家最终是什么牌？", &[1]),
    ("记得开头那把我的两张起手牌吗？", &[1]),
    ("What did the dealer reveal in the second hand?", &[2]),
    ("先后两局都有哪些已经出过的牌？", &[1, 2]),
    ("能看到新一局庄家的暗牌吗？", &[]),
];

const CASES_SHORT_SHOE: &[(&str, &[u64])] = &[
    ("弃牌堆里上一手具体已经出现过哪些牌？", &[1]),
    ("我这一靴第一局的手牌和庄家的底牌是什么？", &[1]),
    ("Which cards were swept away after the opening hand?", &[1]),
    ("还没发出来的牌别猜。", &[]),
];

const CASES_CIPHER: &[(&str, &[u64])] = &[
    ("第一轮试的组合，有几个符文只是位置不对？", &[1]),
    ("第二轮全中和半中各几个？", &[2]),
    ("记得第三次错位了几枚吗？", &[3]),
    ("What score did our winning attempt get?", &[4]),
    ("把第 1、3 轮各自的反馈对比一下", &[1, 3]),
    ("第五轮用了什么组合？", &[]),
];

fn cards(hand: &Value) -> Vec<Value> {
    hand.as_array()
        .unwrap()
        .iter()
        .map(|card| {
            assert_ne!(card["hidden"], true);
            assert_ne!(card["card"], "??");
            card["card"].clone()
        })
        .collect()
}

fn settled(frame: &Value) -> Option<(u64, Value)> {
    (frame["hand_phase"] == "settled").then(|| {
        (
            frame["hand_number"].as_u64().unwrap(),
            json!({
                "player_cards": cards(&frame["player_hand"]),
                "dealer_cards": cards(&frame["dealer_hand"]),
                "outcome": frame["last_hand_outcome"],
            }),
        )
    })
}

fn proof_map(memories: &[String], module: &str) -> BTreeMap<u64, Value> {
    let mut facts = BTreeMap::new();
    for record in memories {
        let record: Value = serde_json::from_str(record).unwrap();
        let seen = &record["seen"][module];
        if module == "blackjack" {
            if let Some(hands) = seen["recent_settlement"].as_array() {
                for hand in hands {
                    if let Some(number) = hand["hand_number"].as_u64() {
                        facts.insert(
                            number,
                            json!({
                                "player_cards": hand["player_cards"],
                                "dealer_cards": hand["dealer_cards"],
                                "outcome": hand["outcome"],
                            }),
                        );
                    }
                }
            }
        } else if let Some(history) = seen["history"].as_array() {
            for attempt in history {
                if let Some(number) = attempt["attempt"].as_u64() {
                    facts.insert(number, cipher_fact(attempt));
                }
            }
        }
    }
    facts
}

fn cipher_fact(attempt: &Value) -> Value {
    json!({
        "guess": attempt["guess"],
        "exact_hits": attempt["exact_hits"],
        "partial_hits": attempt["partial_hits"],
    })
}

#[test]
#[ignore = "requires a local MiDot replay; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_deduction_game_replay_recalls_public_card_and_cipher_evidence() {
    let replay = read_capture("MOT_DEDUCTION_MEMORY_REPLAY");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (mut hits, mut expected, mut zero) = (0, 0, 0);
    for (name, module, cases, count) in [
        ("classic", "blackjack", CASES_CLASSIC, 2),
        ("short_shoe", "blackjack", CASES_SHORT_SHOE, 1),
        ("cipher", "rune_cipher", CASES_CIPHER, 4),
    ] {
        let (provider, session) = fixture(&listener);
        let namespace = session.lock().unwrap().namespace.clone();
        let frames = replay[name]["frames"].as_array().unwrap();
        let mut current = Value::Null;
        for (index, snapshot) in frames.iter().enumerate() {
            assert!(snapshot.get("_secret_shoe").is_none());
            assert!(snapshot.get("_secret_code").is_none());
            if snapshot["hand_phase"] == "player_turn" {
                assert_eq!(
                    snapshot["dealer_hand"][1],
                    json!({"card":"??","hidden":true})
                );
                assert_eq!(snapshot["recent_settlement"], json!([]));
            }
            current = projection(module, 1, index as u64 + 1, snapshot);
            push_context(
                &provider,
                &format!("deduction:{name}:{index}"),
                current.clone(),
            );
        }
        let known: BTreeMap<_, _> = if module == "blackjack" {
            assert_eq!(frames.last().unwrap()["hand_phase"], "player_turn");
            frames.iter().filter_map(settled).collect()
        } else {
            frames.last().unwrap()["history"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| (row["attempt"].as_u64().unwrap(), cipher_fact(row)))
                .collect()
        };
        assert_eq!(known.len(), count);

        for &(query, ids) in cases {
            let actual = proof_map(
                &provider.compose_epoch_memories(
                    &session,
                    &namespace,
                    1,
                    &current,
                    &[],
                    &HashSet::new(),
                    Some(query),
                ),
                module,
            );
            let mut matched = 0;
            for (id, value) in actual {
                assert_eq!(
                    known.get(&id),
                    Some(&value),
                    "{query}: unexpected evidence {id}"
                );
                matched += usize::from(ids.contains(&id));
            }
            hits += matched;
            expected += ids.len();
            zero += usize::from(!ids.is_empty() && matched == 0);
            eprintln!(
                "DEDUCTION_MEMORY_CASE {name} {query} hit={matched}/{}",
                ids.len()
            );
        }
        let stored = provider
            .store
            .recall_for_epoch_and_timelines(&namespace, 1, &[], 96);
        eprintln!(
            "DEDUCTION_MEMORY_STORED {name} found={}/{}",
            proof_map(&stored, module).len(),
            known.len()
        );
        assert_eq!(proof_map(&stored, module), known);
        let reset = projection(module, 2, 1, &replay[name]["reset"]);
        push_context(&provider, &format!("deduction:{name}:reset"), reset.clone());
        let after_reset = provider.compose_epoch_memories(
            &session,
            &namespace,
            2,
            &reset,
            &[],
            &HashSet::new(),
            Some("以前的线索还在吗？"),
        );
        assert!(proof_map(&after_reset, module).is_empty());
    }
    eprintln!("DEDUCTION_MEMORY_TOTAL recall={hits}/{expected} zero={zero} forbidden=0");
    assert_eq!(hits, expected);
}
