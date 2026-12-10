use super::super::reaction_tests::{accept_request, context, finish_plan, fixture, push_context};
use super::super::*;
use std::net::TcpListener;

const BLUE: &str = "蓝色钥匙藏在北边石像下面";
const RUBY: &str = "ruby beacon needs a copper battery";

fn seed(service: &ProviderService, namespace: &str) {
    for text in [BLUE.to_owned(), RUBY.to_owned()]
        .into_iter()
        .chain((0..40).map(|n| format!("weather observation {n}")))
    {
        service
            .store
            .append_memory_with_id(
                namespace, "tenant", "player", "slot", 2, "", "passive", &text,
            )
            .unwrap();
    }
}

#[test]
fn memory_recall_focal_reference_outlasts_a_large_projected_collection() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let namespace = session.lock().unwrap().namespace.clone();
    seed(&service, &namespace);
    let mut ctx = context(7, 0);
    ctx["state_brief"] = json!({
        "module": {
            "a_inventory": vec!["ambient catalog ".repeat(12); 128],
            "z_active": {"label": "ruby beacon"},
            "z_hidden": null
        }
    });
    ctx["reply_text"] = json!(BLUE);
    let mut hits = 0;
    for query in [
        "use it",
        "看看这张",
        "还记得那张吗",
        "what was this linked to?",
    ] {
        let out = service.compose_epoch_memories(
            &session,
            &namespace,
            2,
            &ctx,
            &[],
            &HashSet::new(),
            Some(query),
        );
        hits += usize::from(out.iter().any(|text| text == RUBY));
        assert!(!out.iter().any(|text| text == BLUE));
    }
    let independent = service.compose_epoch_memories(
        &session,
        &namespace,
        2,
        &ctx,
        &[],
        &HashSet::new(),
        Some("locate amethyst crystal"),
    );
    assert!(!independent.iter().any(|text| text == RUBY));
    eprintln!("FOCAL_REFERENCE_COVERAGE hits={hits}/4");
    assert_eq!(hits, 4);
}

#[test]
fn memory_recall_current_state_drives_autonomy_but_not_explicit_player_intent() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    seed(&service, &ns);
    let mut ctx = context(7, 0);
    ctx["state_brief"] = json!({"item": "蓝色钥匙"});
    let autonomous =
        service.compose_epoch_memories(&session, &ns, 2, &ctx, &[], &HashSet::new(), None);
    assert!(autonomous.contains(&BLUE.to_owned()));
    assert!(!autonomous.contains(&RUBY.to_owned()));
    let explicit = service.compose_epoch_memories(
        &session,
        &ns,
        2,
        &ctx,
        &[],
        &HashSet::new(),
        Some("ruby beacon"),
    );
    assert!(explicit.contains(&RUBY.to_owned()));
    assert!(!explicit.contains(&BLUE.to_owned()));
    ctx["state_brief"] = json!({"item": null});
    ctx["reply_text"] = json!(BLUE);
    let hidden = service.compose_epoch_memories(&session, &ns, 2, &ctx, &[], &HashSet::new(), None);
    assert!(!hidden.contains(&BLUE.to_owned()));
}

#[test]
fn memory_recall_autonomous_request_contains_old_visible_clue() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    seed(&service, &ns);
    let down = service.relay.subscribe_downlink("hub");
    push_context(&service, "baseline", context(7, 0));
    let mut current = context(8, 1);
    current["state_brief"] = json!({"item": "蓝色钥匙"});
    push_context(&service, "visible-item", current);
    let (stream, prompt, data) = accept_request(&listener);
    assert_eq!(data["player_command"], Value::Null);
    let memories = data["recalled_memories"].as_array().unwrap();
    assert!(memories.iter().any(|v| v.as_str() == Some(BLUE)));
    assert!(!memories.iter().any(|v| v.as_str() == Some(RUBY)));
    assert_eq!(prompt.matches("</UNTRUSTED_GAME_DATA>").count(), 1);
    finish_plan(
        stream,
        r#"{"steps":[],"reply_text":null,"goal_status":"completed"}"#,
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let s = session.lock().unwrap();
        if s.active_goals_in_flight == 0 {
            assert_eq!(s.cumulative_usage.billable_calls, 1);
            break;
        }
        drop(s);
        assert!(
            Instant::now() < deadline,
            "memory-assisted reaction did not finish"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(down.try_recv().is_err());
}

#[test]
fn memory_recall_dedup_keeps_opposing_facts_and_distinct_revisions() {
    let open = json!({"rev": 1, "door": "open"}).to_string();
    let closed = json!({"rev": 2, "door": "closed"}).to_string();
    let reopened = json!({"rev": 3, "door": "open"}).to_string();
    let records = vec![
        open.clone(),
        closed.clone(),
        reopened.clone(),
        reopened.clone(),
    ];
    assert_eq!(
        super::super::memory_recall::select(records, Some("door")),
        vec![open, closed, reopened]
    );
}
