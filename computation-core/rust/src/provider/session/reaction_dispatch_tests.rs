use super::super::reaction_tests::{accept_request, context, finish_plan, fixture, push_context};
use super::*;
use std::net::TcpListener;

#[test]
fn reaction_invalid_revision_cannot_poison_context_or_start_a_command() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    push_context(&service, "baseline", context(7, 0));
    for (field, invalid) in [
        ("epoch", Value::Null),
        ("epoch", json!(0)),
        ("rev", json!(-1)),
        ("rev", json!("8")),
        ("rev", json!(0)),
    ] {
        let mut ctx = context(8, 1);
        ctx[field] = invalid;
        ctx["player_command"] = json!("do not run malformed commands");
        push_context(&service, "invalid", ctx);
        let s = session.lock().unwrap();
        assert_eq!(s.context().unwrap()["rev"], 7);
        assert_eq!(s.last_known_rev, 7);
        assert_eq!(s.goal_generation, 0);
    }
}

#[test]
fn reaction_refreshes_reserved_snapshot_and_evidence_before_inference() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let (service, session) = fixture(&listener);
    push_context(&service, "baseline", context(7, 0));
    // Reserve without launching the worker yet: a deterministic scheduling barrier.
    let (generation, old, baseline) = {
        let mut s = session.lock().unwrap();
        let (ticket, _) = s
            .reaction
            .observe(&context(8, 1), true, true, now_ms())
            .unwrap();
        s.reaction.baseline = s
            .context()
            .and_then(super::super::reaction_evidence::ReactionBaseline::capture);
        s.set_context(&context(8, 1));
        s.last_known_rev = 8;
        reserve_reaction(&mut s, ticket, now_ms()).unwrap()
    };
    push_context(&service, "newer-during-reservation", context(9, 2));
    let svc = Arc::clone(&service);
    let worker = std::thread::spawn(move || {
        svc.invoke_session_inner(
            "fixture",
            json!({"context": old, "trigger": "proactive"}),
            Some(generation),
            baseline,
        )
    });
    let (stream, _, data) = accept_request(&listener);
    assert_eq!(data["state_brief"]["phase"], 2);
    let feedback: Value =
        serde_json::from_str(data["active_goal"]["runtime_feedback"].as_str().unwrap()).unwrap();
    assert_eq!(feedback["reaction_observation"]["from_rev"], 7);
    assert_eq!(feedback["reaction_observation"]["to_rev"], 9);
    assert_eq!(feedback["reaction_observation"]["changes"][0]["after"], 2);
    finish_plan(
        stream,
        r#"{"steps":[],"reply_text":null,"goal_status":"completed"}"#,
    );
    assert_eq!(worker.join().unwrap().unwrap()["goal_status"], "completed");
    assert_eq!(session.lock().unwrap().cumulative_usage.billable_calls, 1);
}

#[test]
fn reaction_model_failure_is_visible_without_unsolicited_error_chat() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let (service, session) = fixture(&listener);
    let down = service.relay.subscribe_downlink("hub");
    push_context(&service, "baseline", context(7, 0));
    push_context(&service, "trigger", context(8, 1));
    let (stream, _, _) = accept_request(&listener);
    finish_plan(
        stream,
        "invalid model output with sensitive diagnostic text",
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let s = session.lock().unwrap();
        if let Some(activity) = s.activities.back() {
            assert_eq!(activity.goal_status, "failed");
            assert_eq!(activity.intent_summary, "proactive_planning_failed");
            break;
        }
        drop(s);
        assert!(Instant::now() < deadline, "failure not recorded");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        down.try_recv().is_err(),
        "autonomous model errors must not spam chat"
    );
}

#[test]
fn reaction_pending_and_reserved_work_survive_idle_eviction() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    push_context(&service, "baseline", context(7, 0));
    let ticket = {
        let mut s = session.lock().unwrap();
        let (ticket, _) = s
            .reaction
            .observe(&context(8, 1), true, true, now_ms())
            .unwrap();
        s.set_context(&context(8, 1));
        s.last_known_rev = 8;
        ticket
    };
    assert_eq!(service.evict_idle_sessions(0)["evicted_now"], 0);
    {
        let mut s = session.lock().unwrap();
        assert!(reserve_reaction(&mut s, ticket, now_ms()).is_some());
        assert_eq!(s.active_goals_in_flight, 0);
    }
    assert_eq!(service.evict_idle_sessions(0)["evicted_now"], 0);
    {
        let mut s = session.lock().unwrap();
        s.reaction.pause();
        interrupt_goal(&mut s);
    }
    assert_eq!(service.evict_idle_sessions(0)["evicted_now"], 1);
    assert!(session.lock().unwrap().context_evicted);
}

#[test]
fn reaction_stop_during_inference_discards_late_actions_and_chat() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let (service, session) = fixture(&listener);
    let down = service.relay.subscribe_downlink("hub");
    push_context(&service, "baseline", context(7, 0));
    push_context(&service, "trigger", context(8, 1));
    let (stream, _, _) = accept_request(&listener);
    service.handle_hub_event(
        "hub",
        json!({
            "session_id": "g2a-fixture", "event": "execution.stopped", "payload": {"epoch": 2}
        }),
    );
    finish_plan(
        stream,
        r##"{"steps":[["#01","companion",{}]],"reply_text":"我来补位。","goal_status":"completed"}"##,
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let s = session.lock().unwrap();
        if s.active_goals_in_flight == 0 {
            assert!(s.active_goal_objective.is_none());
            assert!(s.reaction.paused);
            break;
        }
        drop(s);
        assert!(
            Instant::now() < deadline,
            "stopped reaction did not release its flight"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        down.try_recv().is_err(),
        "late model output must not execute or speak"
    );
}
