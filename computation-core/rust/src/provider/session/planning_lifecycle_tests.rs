//! Use the first HTTP request as a barrier: replace/stop the goal before its SSE reply.
use super::reaction_tests::{accept_request, context, finish_plan, fixture, push_context};
use super::*;
use std::net::TcpListener;
use std::thread::{self, JoinHandle};

#[path = "planner_retirement_tests.rs"]
mod retirement;

const HANDOFF: &str = r#"{"steps":[],"handoff":"deliberate","goal_status":"continue"}"#;
const OLD_PLAN: &str =
    r##"{"steps":[["#01","companion",{}]],"reply_text":"旧计划","goal_status":"completed"}"##;
const NEW_PLAN: &str = r#"{"steps":[],"reply_text":"新回答","goal_status":"completed"}"#;

fn listener() -> TcpListener {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    listener
}

fn invoke(
    service: &Arc<ProviderService>,
    command: &'static str,
    rev: u64,
    submit: bool,
) -> JoinHandle<Result<Value, String>> {
    let service = Arc::clone(service);
    thread::spawn(move || {
        service.invoke_session(
            "fixture",
            json!({
                "context": context(rev, rev - 7), "command": command,
                "auto_submit": submit, "max_rounds": 2,
            }),
        )
    })
}

fn stop(service: &Arc<ProviderService>) {
    service.handle_hub_event(
        "hub",
        json!({"session_id":"g2a-fixture", "event":"execution.stopped", "payload":{"epoch":2}}),
    );
}

#[test]
fn preview_replaced_by_player_never_returns_or_records_the_late_plan() {
    let model = listener();
    let (service, session) = fixture(&model);
    let down = service.relay.subscribe_downlink("hub");
    let old = invoke(&service, "旧目标", 7, false);
    let (first, _, _) = accept_request(&model);
    let new = invoke(&service, "新目标", 8, false);
    let (second, _, data) = accept_request(&model);
    assert_eq!(data["player_command"], "新目标");
    finish_plan(first, OLD_PLAN);
    let result = old.join().unwrap();
    {
        let s = session.lock().unwrap();
        assert_eq!(s.active_goal_objective.as_deref(), Some("新目标"));
        assert_eq!(s.last_known_rev, 8);
        assert_eq!(s.active_goals_in_flight, 1);
    }
    finish_plan(second, NEW_PLAN);
    let fresh = new.join().unwrap().unwrap();
    assert_eq!(result.unwrap_err(), "stale_goal_generation_superseded");
    assert_eq!(fresh["reply_text"], "新回答");
    assert_eq!(fresh["activity_seq"], 1);
    let s = session.lock().unwrap();
    assert_eq!(s.activities.len(), 1);
    assert_eq!(s.activities[0].reply_text.as_deref(), Some("新回答"));
    assert_eq!(s.cumulative_usage.billable_calls, 2);
    assert_eq!(s.active_goals_in_flight, 0);
    assert!(down.try_recv().is_err());
}

#[test]
fn preview_late_reply_is_discarded_after_stop_or_epoch_change() {
    for change_epoch in [false, true] {
        let model = listener();
        let (service, session) = fixture(&model);
        let old = invoke(&service, "给个预览", 7, false);
        let (stream, _, _) = accept_request(&model);
        if change_epoch {
            let mut next = context(1, 1);
            next["epoch"] = json!(3);
            push_context(&service, "new-scene", next);
        } else {
            stop(&service);
        }
        finish_plan(stream, OLD_PLAN);
        assert_eq!(
            old.join().unwrap().unwrap_err(),
            "stale_goal_generation_superseded"
        );
        let s = session.lock().unwrap();
        assert!(s.activities.is_empty());
        assert!(s.active_goal_objective.is_none());
        assert_eq!(s.cumulative_usage.billable_calls, 1);
        assert_eq!(s.memory_epoch, if change_epoch { 3 } else { 2 });
    }
}

#[test]
fn stopped_opening_does_not_launch_a_second_model_request() {
    let model = listener();
    let (service, session) = fixture(&model);
    session.lock().unwrap().frozen_scope["allow_chat"] = json!(false);
    let down = service.relay.subscribe_downlink("hub");
    let idle_refs = Arc::strong_count(&service.endpoint_negotiation);
    let goal = invoke(&service, "协助", 7, true);
    let (first, prompt, _) = accept_request(&model);
    assert!(prompt.contains("MODE = OPENING"));
    stop(&service);
    // The session can exit before the underlying HTTP call returns.
    assert_eq!(goal.join().unwrap().unwrap()["goal_status"], "superseded");
    assert!(Arc::strong_count(&service.endpoint_negotiation) > idle_refs);
    finish_plan(first, HANDOFF);
    // A planner owns the negotiation handle through any speculative handoff.
    // Wait for its release, not a fixed delay that can miss a slow second POST.
    let deadline = Instant::now() + Duration::from_secs(5);
    while Arc::strong_count(&service.endpoint_negotiation) > idle_refs {
        assert!(
            matches!(model.accept(), Err(e) if e.kind() == io::ErrorKind::WouldBlock),
            "stopped opening launched another model request"
        );
        assert!(Instant::now() < deadline, "planner did not retire");
        thread::sleep(Duration::from_millis(5));
    }
    assert!(matches!(model.accept(), Err(e) if e.kind() == io::ErrorKind::WouldBlock));
    assert!(down.try_recv().is_err());
    let s = session.lock().unwrap();
    assert_eq!(s.cumulative_usage.billable_calls, 1);
    assert_eq!(s.activities.back().unwrap().goal_status, "superseded");
}

#[test]
fn opening_handoff_uses_the_newest_push_received_during_inference() {
    let model = listener();
    let (service, session) = fixture(&model);
    session.lock().unwrap().frozen_scope["allow_chat"] = json!(false);
    let goal = invoke(&service, "当前局面如何", 7, true);
    let (first, _, data) = accept_request(&model);
    assert_eq!(data["state_brief"]["phase"], 0);
    push_context(&service, "latest", context(9, 2));
    push_context(&service, "out-of-order", context(8, 1));
    finish_plan(first, HANDOFF);
    let (second, _, next) = accept_request(&model);
    finish_plan(second, NEW_PLAN);
    let result = goal.join().unwrap().unwrap();
    assert_eq!(next["state_brief"]["phase"], 2);
    assert_eq!(next["player_command"], "当前局面如何");
    assert_eq!(result["goal_status"], "completed");
    assert_eq!(result["usage"]["billable_calls"], 2);
    assert!(matches!(model.accept(), Err(e) if e.kind() == io::ErrorKind::WouldBlock));
}

#[test]
fn late_pull_cannot_rewind_a_push_received_after_queue_settlement() {
    let model = listener();
    let (service, session) = fixture(&model);
    session.lock().unwrap().frozen_scope["allow_chat"] = json!(false);
    let down = service.relay.subscribe_downlink("hub");
    let goal = invoke(&service, "继续协助", 7, true);
    let (first, _, _) = accept_request(&model);
    finish_plan(
        first,
        r##"{"steps":[["#01","companion",{}]],"goal_status":"continue"}"##,
    );
    let settled = context(8, 1);
    for operation in ["queue.submit", "context.pull"] {
        let raw = down.recv_timeout(Duration::from_secs(5)).unwrap();
        let frame: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(frame["body"]["operation"], operation);
        let result = if operation == "queue.submit" {
            json!({
                "queue_id": frame["body"]["payload"]["queue_id"],
                "queue_state":"completed", "latest_context":settled,
                "step_receipts":[{
                    "step_index":0, "method_id":"#01", "actor":"companion",
                    "state":"succeeded", "effect_summary":{"changed":true}
                }]
            })
        } else {
            // A push arrives while the older pull is already in flight.
            push_context(&service, "during-pull", context(9, 2));
            settled.clone()
        };
        service
            .relay
            .handle_uplink(
                "hub",
                json!({
                    "kind":"reply", "tunnel_req_id":frame["tunnel_req_id"],
                    "reply":{
                        "request_id":frame["body"]["request_id"],
                        "g2a_version":g2a_origin::G2A_WIRE_VERSION,
                        "acceptance":"accepted", "result":result
                    }
                }),
            )
            .unwrap();
    }
    let (second, _, data) = accept_request(&model);
    finish_plan(second, NEW_PLAN);
    let result = goal.join().unwrap().unwrap();
    assert_eq!(data["state_brief"]["phase"], 2);
    assert_eq!(result["goal_status"], "completed");
    assert_eq!(result["step_receipts"].as_array().unwrap().len(), 1);
    let s = session.lock().unwrap();
    assert_eq!(s.last_known_rev, 9);
    assert_eq!(s.context().unwrap()["rev"], 9);
    assert!(down.try_recv().is_err());
}

#[test]
fn live_opening_still_hands_off_once_and_accounts_for_both_requests() {
    let model = listener();
    let (service, session) = fixture(&model);
    session.lock().unwrap().frozen_scope["allow_chat"] = json!(false);
    let goal = invoke(&service, "协助", 7, true);
    let (first, _, _) = accept_request(&model);
    finish_plan(first, HANDOFF);
    let (second, _, data) = accept_request(&model);
    assert_eq!(data["player_command"], "协助");
    finish_plan(second, NEW_PLAN);
    let result = goal.join().unwrap().unwrap();
    assert_eq!(result["goal_status"], "completed");
    assert_eq!(result["rounds_executed"], 2);
    assert_eq!(result["usage"]["billable_calls"], 2);
    assert_eq!(session.lock().unwrap().cumulative_usage.billable_calls, 2);
    assert!(matches!(model.accept(), Err(e) if e.kind() == io::ErrorKind::WouldBlock));
}

#[test]
fn player_who_keeps_the_controls_gets_advice_without_a_queue() {
    let model = listener();
    let (service, session) = fixture(&model);
    // Suppress separate chat output so any downlink would be gameplay.
    session.lock().unwrap().frozen_scope["allow_chat"] = json!(false);
    let down = service.relay.subscribe_downlink("hub");
    let command = "我自己操作，你只告诉我下一步。";
    let goal = invoke(&service, command, 7, true);
    let (stream, _, data) = accept_request(&model);
    let budget = data["active_goal"]["max_steps_this_round"].clone();
    finish_plan(
        stream,
        r##"{"steps":[["#01","companion",{}]],"reply_text":"先检查前方","goal_status":"completed"}"##,
    );
    assert_eq!(budget, 0, "a player asking for advice must retain control");
    let result = goal.join().unwrap().unwrap();
    assert_eq!(
        result["reply_text"],
        "这轮没有替你操作。刚才没能给出可靠的提示。"
    );
    assert!(down.try_recv().is_err());

    let goal = invoke(&service, command, 8, true);
    let (stream, _, data) = accept_request(&model);
    assert_eq!(data["active_goal"]["max_steps_this_round"], 0);
    finish_plan(
        stream,
        r#"{"steps":[],"reply_text":"先检查前方","goal_status":"completed"}"#,
    );
    assert_eq!(goal.join().unwrap().unwrap()["reply_text"], "先检查前方");
    assert!(down.try_recv().is_err());
    assert_eq!(
        session.lock().unwrap().frozen_scope["permitted_methods"]["#01"],
        json!(["companion"])
    );
}
