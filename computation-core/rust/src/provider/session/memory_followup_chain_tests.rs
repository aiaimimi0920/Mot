use super::*;

fn exercise_chain(perf: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let board = panel();
    let mut two = board.clone();
    two["state_brief"]["lab"]["gauges"]
        .as_array_mut()
        .unwrap()
        .pop();
    let rows = observations(192);
    for row in &rows {
        service
            .store
            .append_memory_with_id(&ns, "tenant", "player", "slot", 1, "lab", "passive", row)
            .unwrap()
            .unwrap();
    }
    let start = |ctx: &Value| {
        let mut s = session.lock().unwrap();
        s.clear_epoch_memory();
        s.memory_epoch = 2;
        s.last_known_epoch = 2;
        s.last_known_rev = 1;
        delivered(&mut s, ctx, FIRST, "completed");
    };
    let send = |ctx: &Value, q: &str| delivered(&mut session.lock().unwrap(), ctx, q, "completed");
    let compose = |ctx: &Value, q: &str| {
        service.compose_epoch_memories(&session, &ns, 2, ctx, &[], &Default::default(), Some(q))
    };
    let other = "那另一台呢？";
    if perf {
        for (name, ctx, q) in [
            ("memory-chain-other-192", &two, other),
            ("memory-chain-side-192", &board, "那左边那个呢？"),
            ("memory-chain-missing-192", &board, MISSING),
            ("memory-chain-ambiguous-192", &board, other),
        ] {
            start(ctx);
            send(ctx, NEXT);
            eprintln!("{name} records={}", compose(ctx, q).len());
            crate::provider::perf::measure(name, 80, || {
                std::hint::black_box(compose(ctx, q));
            });
        }
        return;
    }
    let check = |ctx: &Value, q: &str, indices: &[usize], depth: usize| {
        let mut result = compose(ctx, q);
        let chat: Value = serde_json::from_str(&result.pop().unwrap()).unwrap();
        assert_eq!(chat["prior_dialogue"].as_array().unwrap().len(), depth);
        assert_eq!(chat["prior_dialogue"][0]["objective"], FIRST);
        assert_eq!(chat["linked_questions"], depth);
        assert_eq!(result.len(), indices.len(), "{q}");
        for (row, i) in result.iter().zip(indices) {
            assert_eq!(row, &rows[*i]);
        }
    };
    start(&two);
    send(&two, NEXT);
    check(&two, other, &[0, 190], 2);
    send(&two, other);
    check(&two, other, &[1, 191], 3);
    send(&two, other);
    assert_eq!(
        compose(&two, other).len(),
        25,
        "first question outside prompt"
    );
    start(&board);
    send(&board, "那中间的呢？");
    check(&board, "那一号呢？", &[0, 190], 2);
    check(&board, MISSING, &[], 2);
    assert_eq!(compose(&board, other).len(), 25);
    for (ctx, middle, status) in [
        (&two, NEXT, "completed"),
        (&board, NEXT, "blocked"),
        (&board, "那第四台呢？", "completed"),
        (&board, "那第二台阀门呢？", "completed"),
        (&board, "那另一个呢？", "completed"),
        (&board, "那第二台呢？打开它", "completed"),
    ] {
        start(&board);
        delivered(&mut session.lock().unwrap(), ctx, middle, status);
        assert_eq!(compose(&board, NEXT).len(), 25, "{middle} {status}");
    }
    start(&board);
    session.lock().unwrap().goal_generation += 1;
    send(&board, NEXT);
    assert_eq!(compose(&board, MISSING).len(), 25, "gap before middle turn");
    start(&board);
    for q in [FIRST, NEXT] {
        let mut s = session.lock().unwrap();
        let (gen, reset) = (s.goal_generation, s.dialogue_reset);
        let anchor = crate::provider::session::NumberAnchor::capture(q, &board, gen);
        s.commit_dialogue(gen, 2, reset, q, "completed", &"长".repeat(150), anchor);
        s.goal_generation += 1;
    }
    let result = compose(&board, MISSING);
    assert_eq!(result.len(), 25, "field hidden by byte limit");
    let chat: Value = serde_json::from_str(result.last().unwrap()).unwrap();
    assert!(chat.get("linked_questions").is_none());
    assert_eq!(chat["prior_dialogue"].as_array().unwrap().len(), 1);
}

#[test]
fn memory_followup_chain_dialogue_matches_original_wire_bytes() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (_, session) = fixture(&listener);
    let mut s = session.lock().unwrap();
    s.memory_epoch = 2;
    let mut turns = Vec::new();
    for n in [1, 2, 3, 4, 32, 108, 0, 1, 2] {
        let objective = format!("问题{n}\\\"\n");
        let reply = format!("答{}", "\\\0中\"".repeat(n));
        let (gen, reset) = (s.goal_generation, s.dialogue_reset);
        s.commit_dialogue(gen, 2, reset, &objective, "completed", &reply, None);
        turns.push(json!({"objective":objective, "goal_status":"completed",
            "delivered_reply":crate::provider::session::prompt_bounded_text(&reply,420)}));
        let expected = (1..=turns.len().min(3))
            .rev()
            .map(|count| json!({"prior_dialogue":&turns[turns.len()-count..]}).to_string())
            .find(|record| record.len() <= 1024);
        assert_eq!(s.recall_dialogue(2), expected);
    }
}

#[test]
fn memory_followup_chain_tracks_the_last_target_and_breaks_on_gaps() {
    exercise_chain(false);
}

#[test]
#[ignore = "manual release benchmark: SQLite and multi-turn dialogue composition"]
fn perf_memory_chain_composition_192() {
    exercise_chain(true);
}
