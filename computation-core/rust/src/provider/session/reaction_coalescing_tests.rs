use super::reaction_tests::{accept_request, context, finish_plan, fixture, push_context};
use super::*;
use std::net::TcpListener;

fn hp_context(rev: u64, hp: u64, hidden: Value) -> Value {
    let mut ctx = context(rev, 0);
    ctx["state_brief"] = json!({"hp": hp, "hidden": hidden});
    ctx
}

fn wait_finished(session: &Mutex<ProviderSession>, count: usize) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let s = session.lock().unwrap();
        if s.activities.len() == count && s.active_goals_in_flight == 0 {
            assert!(s.active_goal_objective.is_none());
            return;
        }
        drop(s);
        assert!(Instant::now() < deadline, "proactive goal did not finish");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn reaction_cooldown_prompt_compares_first_baseline_to_latest_quiet_push() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let (service, session) = fixture(&listener);
    let down = service.relay.subscribe_downlink("hub");
    push_context(
        &service,
        "baseline",
        hp_context(7, 80, json!("old location")),
    );
    push_context(&service, "first", hp_context(8, 70, json!("old location")));
    let (stream, _, first) = accept_request(&listener);
    let first_feedback: Value =
        serde_json::from_str(first["active_goal"]["runtime_feedback"].as_str().unwrap()).unwrap();
    assert_eq!(first_feedback["reaction_observation"]["from_rev"], 7);
    finish_plan(
        stream,
        r#"{"steps":[],"reply_text":null,"goal_status":"completed"}"#,
    );
    wait_finished(&session, 1);

    // Both important pushes and an ordinary refresh are coalesced by the real
    // event path, not by manually supplying a baseline to reserve_reaction.
    push_context(
        &service,
        "second",
        hp_context(9, 40, json!("changed location")),
    );
    push_context(&service, "third", hp_context(10, 25, Value::Null));
    let mut quiet = hp_context(11, 20, Value::Null);
    quiet.as_object_mut().unwrap().remove("extensions_data");
    push_context(&service, "quiet", quiet);

    let (stream, prompt, data) = accept_request(&listener);
    assert_eq!(data["player_command"], Value::Null);
    assert_eq!(data["state_brief"]["hp"], 20);
    let feedback: Value =
        serde_json::from_str(data["active_goal"]["runtime_feedback"].as_str().unwrap()).unwrap();
    let evidence = &feedback["reaction_observation"];
    assert_eq!(evidence["from_rev"], 8);
    assert_eq!(evidence["to_rev"], 11);
    assert_eq!(evidence["baseline_available"], true);
    assert_eq!(
        evidence["changes"],
        json!([{"path": "/state_brief/hp", "before": 70, "after": 20}])
    );
    // The trigger evidence itself must not reintroduce a reconcealed value.
    assert!(!feedback.to_string().contains("location"));
    assert_eq!(prompt.matches("</UNTRUSTED_GAME_DATA>").count(), 1);
    finish_plan(
        stream,
        r#"{"steps":[],"reply_text":null,"goal_status":"completed"}"#,
    );
    wait_finished(&session, 2);
    assert!(
        down.try_recv().is_err(),
        "silent assistance must not issue actions or chat"
    );
    assert_eq!(session.lock().unwrap().cumulative_usage.billable_calls, 2);
}
