use super::*;
use crate::provider::session::ProviderSession;

#[path = "memory_followup_chain_tests.rs"]
mod chain;

const FIRST: &str = "一号仪表的读数是多少？";
const NEXT: &str = "那第二台呢？";
const MISSING: &str = "那右边那个呢？";
const POSITION: &str = "右边的仪表的读数是多少？";

fn delivered(s: &mut ProviderSession, board: &Value, question: &str, status: &str) {
    s.set_context(board);
    let anchor =
        crate::provider::session::NumberAnchor::capture(question, board, s.goal_generation);
    s.commit_dialogue(
        s.goal_generation,
        2,
        s.dialogue_reset,
        question,
        status,
        "二号读数是999",
        anchor,
    );
    s.goal_generation += 1;
}

fn exercise(perf: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let board = panel();
    let rows = observations(192);
    for row in &rows {
        service
            .store
            .append_memory_with_id(&ns, "tenant", "player", "slot", 1, "lab", "passive", row)
            .unwrap()
            .unwrap();
    }
    {
        let mut s = session.lock().unwrap();
        s.memory_epoch = 2;
        s.last_known_epoch = 2;
        s.last_known_rev = 1;
        delivered(&mut s, &board, FIRST, "completed");
    }
    let compose = |q: &str| {
        service.compose_epoch_memories(&session, &ns, 2, &board, &[], &Default::default(), Some(q))
    };
    if perf {
        for (name, q) in [
            ("memory-followup-192", NEXT),
            ("memory-other-side-192", MISSING),
            ("memory-side-192", POSITION),
            ("memory-ambiguous-turn-192", "那另一个呢？"),
        ] {
            eprintln!("{name} records={}", compose(q).len());
            crate::provider::perf::measure(name, 80, || {
                std::hint::black_box(compose(q));
            });
        }
        return;
    }
    let dialogue = session.lock().unwrap().recall_dialogue(2).unwrap();
    for q in [
        NEXT,
        "那２号呢？",
        "那中间的呢？",
        "第二台仪表呢？只答数字或未知。",
    ] {
        let mut result = compose(q);
        assert_eq!(result.pop().as_ref(), Some(&dialogue));
        assert_eq!(result.len(), 2, "{q}");
        assert_eq!(result, [rows[1].clone(), rows[191].clone()], "{q}");
    }
    for q in [
        MISSING,
        POSITION,
        "那三号呢？",
        "第四台呢？",
        "What did the right gauge read?",
    ] {
        assert_eq!(compose(q), [dialogue.clone()], "{q}");
        let (_, note) = crate::provider::llm::short_prompt_snapshot(&compose(q), q, &board);
        assert!(note.contains("not evidence") || note.contains("do not borrow"));
    }
    for q in [
        "那另一个呢？",
        "那第二台阀门呢？",
        "第二台呢？然后操作",
        "第二次呢？",
        "那第０２台呢？",
        "那刚才那个呢？",
        "那二号和三号呢？",
    ] {
        assert_eq!(compose(q).len(), 25, "{q}");
    }
    let mut two = board.clone();
    two["state_brief"]["lab"]["gauges"]
        .as_array_mut()
        .unwrap()
        .pop();
    delivered(&mut session.lock().unwrap(), &two, FIRST, "completed");
    let other = service.compose_epoch_memories(
        &session,
        &ns,
        2,
        &two,
        &[],
        &Default::default(),
        Some("那另一个呢？"),
    );
    assert_eq!(other[..2], [rows[1].clone(), rows[191].clone()]);
    assert_eq!(other.len(), 3);
    assert_eq!(compose(NEXT).len(), 25, "same revision, changed board");
    for (path, value) in [
        ("/allowed_timeline_tags", json!(["another"])),
        ("/rev", json!(5)),
        ("/epoch", json!(3)),
        ("/state_brief/lab/gauges/2/label", json!("y".repeat(5000))),
    ] {
        let mut previous = board.clone();
        *previous.pointer_mut(path).unwrap() = value;
        delivered(&mut session.lock().unwrap(), &previous, FIRST, "completed");
        assert_eq!(compose(NEXT).len(), 25, "{path}");
    }
    for (q, status) in [
        (FIRST, "blocked"),
        ("刚才发生了什么？", "completed"),
        ("第一台阀门的读数是多少？", "completed"),
        ("第四台仪表的读数是多少？", "completed"),
    ] {
        delivered(&mut session.lock().unwrap(), &board, q, status);
        assert_eq!(compose(NEXT).len(), 25, "{q} {status}");
    }
    delivered(&mut session.lock().unwrap(), &board, FIRST, "completed");
    session.lock().unwrap().goal_generation += 1;
    assert_eq!(compose(NEXT).len(), 25, "interrupted turn");
    delivered(&mut session.lock().unwrap(), &board, FIRST, "completed");
    let pending = json!({"rev":194,"seen":{"lab":{"pending":true}}});
    session
        .lock()
        .unwrap()
        .epoch_observations
        .push_back(pending.clone());
    assert!(compose(NEXT).contains(&pending.to_string()));
    session.lock().unwrap().clear_epoch_memory();
    assert_eq!(compose(NEXT).len(), 24);
}

#[test]
fn memory_followup_preserves_ambiguous_positions_and_changed_values() {
    let mut board = panel();
    let mut rows = observations(16);
    rows[5] = rows[5].replace(":63", ":79");
    let focus = |ctx: &Value, q| super::super::focused_number(&rows, q, ctx, 2).map(|r| r.rows);
    let q = "中间的仪表的读数是多少？";
    assert_eq!(
        focus(&board, q).unwrap(),
        [1, 3, 5, 7, 15].map(|i| rows[i].clone())
    );
    for q in [
        "中间的阀门的读数是多少？",
        "What did the center valve read?",
        "一号右边的读数是多少？",
        "右边的读数是多少？打开它",
        "中间的读数是多少？然后呢？",
    ] {
        assert!(focus(&board, q).is_none());
    }
    for position in [json!("center"), Value::Null, json!("front")] {
        board["state_brief"]["lab"]["gauges"][2]["position"] = position;
        assert!(focus(&board, q).is_none());
    }
}

#[test]
fn memory_followup_delivered_turn_reaches_the_next_planner_request() {
    use crate::provider::session::reaction_tests::{accept_request, finish_plan};
    use std::time::Duration;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let (service, session) = fixture(&listener);
    let down = service.relay.subscribe_downlink("hub");
    let ns = session.lock().unwrap().namespace.clone();
    let rows = observations(32);
    for row in &rows {
        service
            .store
            .append_memory_with_id(&ns, "tenant", "player", "slot", 1, "lab", "passive", row)
            .unwrap()
            .unwrap();
    }
    for (q, reply, depth) in [
        (FIRST, "999", 0),
        (NEXT, "888", 1),
        ("那左边那个呢？", "81", 2),
        (MISSING, "未知", 3),
    ] {
        let worker = service.clone();
        let handle = std::thread::spawn(move || {
            worker.invoke_session(
                "fixture",
                json!({"context":panel(),"command":q,"auto_submit":true,"max_rounds":1}),
            )
        });
        let (stream, prompt, data) = accept_request(&listener);
        assert_eq!(data["player_command"], q);
        if depth > 0 {
            assert!(prompt.contains("previous reply is not evidence"));
            let memories = data["recalled_memories"].as_array().unwrap();
            if q == MISSING {
                assert_eq!(memories.len(), 1);
            } else {
                let i = usize::from(q == NEXT);
                assert_eq!(memories.len(), 3);
                assert_eq!(memories[0], rows[i]);
                assert_eq!(memories[1], rows[i + 30]);
            }
            let chat: Value =
                serde_json::from_str(memories.last().unwrap().as_str().unwrap()).unwrap();
            assert_eq!(chat["prior_dialogue"].as_array().unwrap().len(), depth);
            if depth > 1 {
                assert!(prompt.contains("linked_questions"));
                assert_eq!(chat["linked_questions"], depth);
                assert_eq!(chat["prior_dialogue"][1]["delivered_reply"], "888");
            }
            assert_eq!(
                chat["prior_dialogue"][0],
                json!({"objective":FIRST,"delivered_reply":"999","goal_status":"completed"})
            );
        }
        finish_plan(
            stream,
            &json!({"steps":[],"reply_text":reply,"goal_status":"completed"}).to_string(),
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        while !handle.is_finished() {
            assert!(std::time::Instant::now() < deadline);
            let Ok(raw) = down.recv_timeout(Duration::from_millis(30)) else {
                continue;
            };
            let frame: Value = serde_json::from_str(&raw).unwrap();
            assert_eq!(frame["body"]["operation"], "chat.send");
            service
                .relay
                .handle_uplink(
                    "hub",
                    json!({
                        "kind":"reply", "tunnel_req_id":frame["tunnel_req_id"],
                        "reply":{
                            "request_id":frame["body"]["request_id"],
                            "g2a_version":g2a_origin::G2A_WIRE_VERSION,
                            "acceptance":"accepted", "result":{}
                        }
                    }),
                )
                .unwrap();
        }
        assert_eq!(handle.join().unwrap().unwrap()["goal_status"], "completed");
    }
}

#[test]
fn memory_followup_uses_only_the_requested_observations() {
    exercise(false);
}

#[test]
#[ignore = "manual release benchmark: SQLite and dialogue composition"]
fn perf_memory_followup_composition_192() {
    exercise(true);
}
