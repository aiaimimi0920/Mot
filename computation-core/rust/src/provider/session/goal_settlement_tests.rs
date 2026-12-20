//! Drive the real stream consumer; only the model and Hub peers are scripted.
use super::*;
use std::io::Write;

fn completed(frame: &Value, rev: u64) -> Value {
    let mut latest = scene(rev, 99);
    latest["allowed_timeline_tags"] = json!(["shared"]);
    json!({
        "queue_id":frame["body"]["payload"]["queue_id"], "queue_state":"completed",
        "latest_context":latest,
        "step_receipts":[{"step_index":0,"method_id":"#01","actor":"companion",
            "state":"succeeded","effect_summary":{"found":"receipt-marker"}}]
    })
}

fn archive(service: &ProviderService) -> Vec<String> {
    service
        .store
        .recall_for_epoch_and_timelines("ns1", 3, &["shared".into()], 32)
}

fn assert_isolated(service: &ProviderService) {
    assert!(
        !archive(service)
            .iter()
            .any(|r| r.contains("receipt-marker")),
        "unverified effect escaped to another epoch"
    );
    let session = service.lookup_session("fixture").unwrap();
    let s = session.lock().unwrap();
    assert!(
        s.recent_outcomes.is_empty(),
        "unverified effect escaped to another command"
    );
    assert_ne!(s.context().unwrap()["state_brief"]["phase"], 99);
}

#[test]
fn unindexed_success_never_reaches_a_later_goal_or_its_archive() {
    let run = Replay::start(1);
    let svc = Arc::clone(&run.service);
    run.plan(&["#01"], "completed");
    let frame = run.recv("queue.submit");
    let mut result = completed(&frame, 8);
    result["step_receipts"][0]
        .as_object_mut()
        .unwrap()
        .remove("step_index");
    reply(&svc, &frame, result.clone());
    let goal = run.goal.join().unwrap();
    assert_isolated(&svc);
    assert_eq!(goal["goal_status"], "blocked");
    assert_eq!(goal["steps"].as_array().unwrap().len(), 1);
    assert_eq!(goal["step_receipts"], result["step_receipts"]);
}

#[test]
fn foreign_or_missing_queue_identity_cannot_complete_or_cancel_the_goal() {
    for state in ["completed", "cancelled", "missing", "foreign-slot"] {
        let run = Replay::start(1);
        let svc = Arc::clone(&run.service);
        run.plan(&["#01"], "completed");
        let frame = run.recv("queue.submit");
        let mut result = completed(&frame, 8);
        if state == "missing" {
            result.as_object_mut().unwrap().remove("queue_id");
        } else if state == "foreign-slot" {
            result["latest_context"]["slot_id"] = json!("s2");
        } else {
            result["queue_id"] = json!("foreign");
            result["queue_state"] = json!(state);
        }
        reply(&svc, &frame, result);
        let goal = run.finish_with_receipts("blocked", 1, 0);
        assert_eq!(goal["queue_id"], frame["body"]["payload"]["queue_id"]);
        assert_eq!(goal["queue_state"], "unverified");
        assert_isolated(&svc);
    }
}

#[test]
fn matching_cancellation_keeps_raw_receipts_without_recording_effects() {
    let run = Replay::start(1);
    let svc = Arc::clone(&run.service);
    run.plan(&["#01"], "completed");
    let frame = run.recv("queue.submit");
    let mut result = completed(&frame, 8);
    result["queue_state"] = json!("cancelled");
    reply(&svc, &frame, result.clone());
    let goal = run.finish("superseded", 1);
    assert_eq!(goal["queue_state"], "cancelled");
    assert_eq!(goal["step_receipts"], result["step_receipts"]);
    assert_isolated(&svc);
}

#[test]
fn missing_projection_allows_verification_but_not_action_or_memory_replay() {
    let run = Replay::start(2);
    let svc = Arc::clone(&run.service);
    run.plan(&["#01"], "completed");
    let frame = run.recv("queue.submit");
    let mut result = completed(&frame, 8);
    result.as_object_mut().unwrap().remove("latest_context");
    reply(&svc, &frame, result);
    reply(&svc, &run.recv("context.pull"), scene(9, 2));
    let data = run.plan(&[], "completed");
    let goal = run.finish("completed", 1);
    assert_eq!(goal["queue_state"], "unverified");
    assert_eq!(data["active_goal"]["max_steps_this_round"], 0);
    assert_eq!(data["state_brief"]["phase"], 2);
    assert!(!data.to_string().contains("receipt-marker"));
    assert_isolated(&svc);
}

#[test]
fn stale_or_misbound_first_microbatch_cannot_release_a_buffered_tail() {
    for stale in [true, false] {
        let run = Replay::start(1);
        let svc = Arc::clone(&run.service);
        let (mut stream, _, _) = accept_request(&run.model);
        let part = json!({"choices":[{"delta":{"content":r##"{"steps":[["#01"],"##}}]});
        write!(stream, "data: {part}\n\n").unwrap();
        stream.flush().unwrap();
        let frame = run.recv("queue.submit");
        assert_eq!(
            frame["body"]["payload"]["steps"].as_array().unwrap().len(),
            1
        );
        finish_plan(stream, r##"["#02"]],"goal_status":"completed"}"##);
        let mut result = completed(&frame, if stale { 6 } else { 8 });
        if !stale {
            result["step_receipts"][0]["actor"] = json!("player");
        }
        reply(&svc, &frame, result);
        run.finish("blocked", 1);
        assert_isolated(&svc);
    }
}

#[test]
fn duplicate_success_is_not_evidence_for_verify_and_costs_only_submitted_steps() {
    let run = Replay::start(2);
    let svc = Arc::clone(&run.service);
    run.plan(&["#01", "#02"], "completed");
    let frame = run.recv("queue.submit");
    let mut result = completed(&frame, 8);
    result["step_receipts"] = json!(vec![result["step_receipts"][0].clone(); 2]);
    reply(&svc, &frame, result);
    reply(&svc, &run.recv("context.pull"), scene(9, 2));
    let (verify, prompt, data) = accept_request(&run.model);
    finish_plan(verify, r#"{"steps":[],"goal_status":"blocked"}"#);
    let goal = run.finish("blocked", 2);
    assert!(prompt.contains("MODE = VERIFY"));
    assert_eq!(data["state_brief"]["phase"], 2);
    assert_eq!(data["active_goal"]["max_steps_this_round"], 0);
    assert_eq!(
        data["active_goal"]["remaining_actions"],
        MAX_GOAL_TOTAL_ACTIONS - 2
    );
    assert_eq!(goal["usage"]["billable_calls"], 2);
    assert!(!prompt.contains("receipt-marker"));
    assert!(data.get("recent_step_outcomes").is_none());
    assert_isolated(&svc);
}

#[test]
fn newer_push_during_submit_prevents_a_stale_success_and_model_retry() {
    let run = Replay::start(2);
    let svc = Arc::clone(&run.service);
    run.plan(&["#01"], "completed");
    let frame = run.recv("queue.submit");
    super::super::super::reaction_tests::push_context(&svc, "during-submit", scene(9, 2));
    reply(&svc, &frame, completed(&frame, 8));
    let (verify, prompt, data) = accept_request(&run.model);
    // Even a model ignoring the verify-only instruction cannot resubmit.
    finish_plan(verify, r##"{"steps":[["#01"]],"goal_status":"completed"}"##);
    let goal = run.finish("blocked", 1);
    assert_eq!(goal["queue_state"], "unverified");
    assert_eq!(data["active_goal"]["max_steps_this_round"], 0);
    assert_eq!(data["state_brief"]["phase"], 2);
    assert!(!prompt.contains("receipt-marker"));
    assert_isolated(&svc);
}

#[test]
fn verified_outcome_still_reaches_session_and_authorized_timeline_once() {
    let run = Replay::start(1);
    let svc = Arc::clone(&run.service);
    run.plan(&["#01"], "completed");
    let frame = run.recv("queue.submit");
    reply(&svc, &frame, completed(&frame, 8));
    run.finish("completed", 1);
    assert_eq!(
        archive(&svc)
            .iter()
            .filter(|r| r.contains("receipt-marker"))
            .count(),
        1
    );
    let session = svc.lookup_session("fixture").unwrap();
    let s = session.lock().unwrap();
    assert_eq!(s.recent_outcomes.len(), 1);
    assert_eq!(
        s.recent_outcomes[0]["queue_id"],
        frame["body"]["payload"]["queue_id"]
    );
    assert_eq!(s.last_known_rev, 8);
}

#[test]
fn desktop_model_failure_after_verified_action_publishes_exactly_one_failed_receipt() {
    let model = TcpListener::bind("127.0.0.1:0").unwrap();
    model.set_nonblocking(true).unwrap();
    let (service, session) = super::super::super::reaction_tests::fixture_with_billing(
        &model,
        MemorySearchConfig::default(),
        true,
    );
    session.lock().unwrap().frozen_scope["allow_chat"] = json!(false);
    let down = service.relay.subscribe_downlink("hub");
    let goal = invoke(&service, 2);
    let run = Replay {
        service,
        model,
        down,
        goal,
    };
    run.plan(&["#01"], "continue");
    run.settle(&["#01"], None, scene(8, 1));
    reply(&run.service, &run.recv("context.pull"), scene(9, 1));
    let (second, _, _) = accept_request(&run.model);
    let svc = Arc::clone(&run.service);
    let charges = || svc.store.billing_response("GET", &[]).1["charges"].clone();
    assert_eq!(charges(), json!([]));
    assert_eq!(session.lock().unwrap().next_activity_seq, 1);
    finish_plan(second, "invalid model output");
    let result = run.finish("failed", 1);
    let rows = charges();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["activity_seq"], 1);
    assert_eq!(rows[0]["billable_calls"], 1);
    assert_eq!(rows[0]["total_tokens"], result["usage"]["total_tokens"]);
    let s = session.lock().unwrap();
    assert_eq!(s.activities.len(), 1);
    assert_eq!(s.activities[0].goal_status, "failed");
}

#[test]
fn desktop_fence_rejects_a_late_completed_round_before_any_checkpoint() {
    let model = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = super::super::super::reaction_tests::fixture_with_billing(
        &model,
        MemorySearchConfig::default(),
        true,
    );
    let mut s = session.lock().unwrap();
    interrupt_goal(&mut s);
    let fence = GoalFence::new(&session, s.goal_generation, s.memory_epoch);
    interrupt_goal(&mut s);
    let mut accepted = UsageMetrics::default();
    let call = UsageMetrics {
        billable_calls: 1,
        total_tokens: 250,
        ..Default::default()
    };
    assert!(!s
        .checkpoint_actions(&service.store, &fence, &mut accepted, &call)
        .unwrap());
    assert_eq!(accepted.billable_calls, 0);
    assert_eq!(s.next_activity_seq, 1);
}
