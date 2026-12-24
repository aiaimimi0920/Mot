use super::*;
use crate::provider::session::NumberAnchor;

#[test]
#[ignore = "requires local MiDot chest projections"]
fn memory_followup_game_replay_revisits_only_the_requested_chest() {
    let chest = read_capture("MOT_CHEST_LONG_REPLAY");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (provider, session) = fixture(&listener);
    let module = "treasure_chest";
    let rounds = chest["royal_rounds"].as_array().unwrap();
    let mut history = Vec::new();
    let current = replay(
        &provider,
        module,
        1,
        rounds
            .iter()
            .flat_map(|r| [r["before"].clone(), r["after"].clone()]),
        &mut history,
    );
    assert_eq!(history.len(), 132);
    let ns = session.lock().unwrap().namespace.clone();
    let endpoints = |q: &str| {
        provider.compose_epoch_memories(&session, &ns, 1, &current, &[], &HashSet::new(), Some(q))
    };
    let expected = labeled(&[(2, "1")]);
    let sightings: Vec<_> = history
        .iter()
        .filter_map(|(_, _, row)| {
            (facts(std::slice::from_ref(row), module) == expected).then_some(row)
        })
        .collect();
    assert_eq!(sightings.len(), 66);
    let prompt = endpoints("本局二号宝箱最早和最后的金额分别是多少？");
    assert_eq!(prompt.len(), 2);
    assert_eq!(prompt, [sightings[0].clone(), sightings[65].clone()]);
    assert!(endpoints("本局一号宝箱最早和最后的金额分别是多少？").is_empty());
    for q in [
        "本局中间那个最近两次的金额分别是多少？",
        "本局二号宝箱最近两次金额相差多少？",
    ] {
        let prompt = endpoints(q);
        assert_eq!(prompt.len(), 2, "{q}");
        assert_eq!(
            prompt,
            [sightings[64].clone(), sightings[65].clone()],
            "{q}"
        );
    }
    assert!(endpoints("本局一号宝箱最近两次的金额分别是多少？").is_empty());
    let trend = "本局中间那个最近五次金额有什么变化？";
    assert_eq!(endpoints(trend).iter().collect::<Vec<_>>(), sightings[61..]);
    assert!(endpoints("本局一号宝箱最近三次金额一直没变吗？").is_empty());
    let peaks = "本局二号宝箱最近五次金额中，哪一次最高？";
    let prompt = endpoints(peaks);
    assert_eq!(prompt.iter().collect::<Vec<_>>(), sightings[61..]);
    let (data, _) = crate::provider::llm::short_prompt_data(&prompt, peaks, &current);
    assert_eq!(
        data["observed_statistic"],
        json!({"field":"reward_yuan","highest_at":[1,2,3,4,5],"lowest_at":[1,2,3,4,5]})
    );
    let compare = "本局三号和二号宝箱最近三次金额，谁的波动范围更小？";
    let prompt = endpoints(compare);
    let mut indices = Vec::new();
    for id in [(2, "1"), (3, "10")] {
        let expected = labeled(&[id]);
        indices.extend(
            history
                .iter()
                .enumerate()
                .rev()
                .filter_map(|(i, (_, _, row))| {
                    (facts(std::slice::from_ref(row), module) == expected).then_some(i)
                })
                .take(3),
        );
    }
    indices.sort_unstable();
    assert_eq!(prompt.len(), 6);
    assert_eq!(
        prompt,
        indices
            .iter()
            .map(|&i| history[i].2.clone())
            .collect::<Vec<_>>()
    );
    let (data, _) = crate::provider::llm::short_prompt_data(&prompt, compare, &current);
    let stat = &data["observed_statistic"];
    assert_eq!(stat["field"], "reward_yuan");
    assert_eq!(stat["leaders"], json!([2, 3]));
    assert!(endpoints("本局一号和二号宝箱最近三次金额，谁的波动范围更小？").is_empty());
    let board = projection(module, 2, 1, &chest["royal_room"]);
    push_context(&provider, "followup:revisit", board.clone());
    assert!(provider
        .compose_epoch_memories(
            &session,
            &ns,
            2,
            &board,
            &[],
            &HashSet::new(),
            Some(compare)
        )
        .is_empty());
    assert!(provider
        .compose_epoch_memories(&session, &ns, 2, &board, &[], &HashSet::new(), Some(peaks))
        .is_empty());
    assert!(provider
        .compose_epoch_memories(&session, &ns, 2, &board, &[], &HashSet::new(), Some(trend))
        .is_empty());
    assert!(provider
        .compose_epoch_memories(
            &session,
            &ns,
            2,
            &board,
            &[],
            &HashSet::new(),
            Some("本局中间那个最近两次的金额分别是多少？")
        )
        .is_empty());
    // Same room, new epoch: the previous pair is no longer a local first/last.
    assert!(provider
        .compose_epoch_memories(
            &session,
            &ns,
            2,
            &board,
            &[],
            &HashSet::new(),
            Some("本局二号宝箱最早和最后的金额分别是多少？")
        )
        .is_empty());
    // Before any dialogue, check the exact latest pair independently of
    // the ranking window. Chest 1 occurs only once in the entire history.
    for (q, ids) in [
        ("三号和一号的最新金额分别是多少？", [(3, "10"), (1, "100")]),
        (
            "中间和右边最后一次看到的金额各是多少？",
            [(2, "1"), (3, "10")],
        ),
    ] {
        let prompt = provider.compose_epoch_memories(
            &session,
            &ns,
            2,
            &board,
            &[],
            &HashSet::new(),
            Some(q),
        );
        let mut indices = ids.map(|id| {
            let expected = labeled(&[id]);
            history
                .iter()
                .rposition(|(_, _, row)| facts(std::slice::from_ref(row), module) == expected)
                .unwrap()
        });
        indices.sort_unstable();
        assert_eq!(prompt, indices.map(|i| history[i].2.clone()), "{q}");
    }
    let first = "一号宝箱的金额是多少？";
    // Alternatives after the same delivered question. An invented reply must
    // not influence which original observations enter the planner's request.
    let deliver = |question: &str| {
        let mut s = session.lock().unwrap();
        let (generation, reset) = (s.goal_generation, s.dialogue_reset);
        let anchor = NumberAnchor::capture(question, &board, generation);
        s.commit_dialogue(generation, 2, reset, question, "completed", "999", anchor);
        s.goal_generation += 1;
        s.recall_dialogue(2).unwrap()
    };
    let dialogue = deliver(first);
    for (q, expected, count) in [
        ("那第二只呢？", labeled(&[(2, "1")]), 2),
        ("那右边那个呢？", labeled(&[(3, "10")]), 2),
        ("那四号呢？", Facts::new(), 0),
        (
            "那另一个呢？",
            labeled(&[(1, "100"), (2, "1"), (3, "10")]),
            24,
        ),
    ] {
        let mut prompt = provider.compose_epoch_memories(
            &session,
            &ns,
            2,
            &board,
            &[],
            &HashSet::new(),
            Some(q),
        );
        assert_eq!(prompt.pop().as_ref(), Some(&dialogue));
        assert_eq!(facts(&prompt, module), expected, "{q}");
        assert_eq!(prompt.len(), count, "{q}");
        assert!(prompt
            .iter()
            .all(|row| history.iter().any(|(_, _, original)| row == original)));
    }
    for (previous, q, expected, depth) in [
        ("那第二只呢？", "那右边那个呢？", labeled(&[(3, "10")]), 2),
        ("那右边那个呢？", "那第一只呢？", labeled(&[(1, "100")]), 3),
    ] {
        deliver(previous);
        let mut prompt = provider.compose_epoch_memories(
            &session,
            &ns,
            2,
            &board,
            &[],
            &HashSet::new(),
            Some(q),
        );
        let chat: Value = serde_json::from_str(&prompt.pop().unwrap()).unwrap();
        assert_eq!(chat["linked_questions"], depth);
        assert_eq!(chat["prior_dialogue"][0]["objective"], first);
        assert_eq!(facts(&prompt, module), expected, "{q}");
        // Chest 1 was opened only once, unlike chest 3. Check the original
        // endpoints, not just the reduced set of facts or an assumed count.
        let matching: Vec<_> = history
            .iter()
            .map(|(_, _, row)| row)
            .filter(|row| facts(std::slice::from_ref(*row), module) == expected)
            .collect();
        let endpoints = match matching.as_slice() {
            [] => panic!("no matching historical observation for {q}"),
            [only] => vec![*only],
            [first, .., last] => vec![*first, *last],
        };
        assert_eq!(prompt.iter().collect::<Vec<_>>(), endpoints, "{q}");
    }
}
