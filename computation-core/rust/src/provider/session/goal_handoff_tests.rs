//! A look-ahead may overlap its own animation, not an independent context update.
use super::*;
use crate::provider::session::reaction_tests::push_context;

const OPENING: [&str; 6] = ["#01", "#02", "#03", "#01", "#02", "#03"];

#[test]
fn malformed_proactive_choice_cannot_default_to_permission() {
    let (_model, service) = model();
    let down = service.relay.subscribe_downlink("hub");
    for choice in [json!("false"), json!(1), Value::Null] {
        let err = service
            .open_session(json!({
                "slot_id":"s1", "hub_id":"hub", "allow_proactive":choice,
            }))
            .unwrap_err();
        assert_eq!(err, "invalid_allow_proactive");
        assert!(down.try_recv().is_err());
    }
}
const OLD_ACTION: &str = r##"{"steps":[["#02"]],"reply_text":"旧局势","memory_note":"旧判断","goal_status":"completed"}"##;

fn overlapping(rounds: usize) -> (Replay, std::net::TcpStream) {
    let run = Replay::start(rounds);
    run.plan(&OPENING, "continue");
    let (second, _, data) = accept_request(&run.model);
    assert_eq!(data["active_goal"]["round"], 2);
    assert_eq!(data["state_brief"]["phase"], 0);
    run.settle(&OPENING, None, scene(8, 1));
    (run, second)
}

#[test]
fn newer_pull_cannot_relabel_speculative_steps_with_a_fresh_revision() {
    let (run, second) = overlapping(2);
    let pull = run.recv("context.pull");
    finish_plan(second, OLD_ACTION);
    // The advertised grants deliberately still allow #02. Validation of the
    // method alone cannot tell that the decision came from the wrong scene.
    reply(&run.service, &pull, scene(9, 2));
    let svc = Arc::clone(&run.service);
    let result = run.finish("blocked", OPENING.len());
    assert_eq!(result["rounds_executed"], 2);
    assert!(result["reply_text"].is_null());
    assert_eq!(
        svc.lookup_session("fixture")
            .unwrap()
            .lock()
            .unwrap()
            .last_known_rev,
        9
    );
    // The superseded response may finish after the activity was published.
    let deadline = Instant::now() + Duration::from_secs(5);
    while svc.store.tenant_usage_totals("t1").0 != 2 {
        assert!(Instant::now() < deadline, "late usage not recorded");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn matching_settlement_still_allows_the_predicted_next_action() {
    let (run, second) = overlapping(2);
    reply(&run.service, &run.recv("context.pull"), scene(8, 1));
    finish_plan(second, r##"{"steps":[["#02"]],"goal_status":"completed"}"##);
    run.settle(&["#02"], None, scene(9, 2));
    let result = run.finish("completed", OPENING.len() + 1);
    assert_eq!(result["usage"]["billable_calls"], 2);
}

#[test]
fn push_during_pull_replans_from_settled_receipts_without_an_extra_round() {
    let (run, second) = overlapping(3);
    let pull = run.recv("context.pull");
    push_context(&run.service, "between-rounds", scene(9, 2));
    finish_plan(second, OLD_ACTION);
    reply(&run.service, &pull, scene(8, 1));
    let (fresh, _, data) = accept_request(&run.model);
    assert_eq!(data["active_goal"]["round"], 3);
    assert_eq!(data["state_brief"]["phase"], 2);
    assert_eq!(
        data["recent_step_outcomes"].as_array().unwrap().len(),
        OPENING.len()
    );
    assert_eq!(
        data["active_goal"]["remaining_actions"],
        MAX_GOAL_TOTAL_ACTIONS - OPENING.len()
    );
    assert!(!data.to_string().contains("旧判断"));
    finish_plan(fresh, r##"{"steps":[["#03"]],"goal_status":"completed"}"##);
    run.settle(&["#03"], None, scene(10, 3));
    let result = run.finish("completed", OPENING.len() + 1);
    assert_eq!(result["rounds_executed"], 3);
    assert!(result["reply_text"].is_null());
}

#[test]
fn push_after_handoff_admission_revokes_both_actions_and_empty_completions() {
    for late in [
        OLD_ACTION,
        r#"{"steps":[],"reply_text":"旧局势","goal_status":"completed"}"#,
    ] {
        let (run, second) = overlapping(2);
        reply(&run.service, &run.recv("context.pull"), scene(8, 1));
        let session = run.service.lookup_session("fixture").unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while session.lock().unwrap().active_goal_round != 2 {
            assert!(Instant::now() < deadline, "second round not admitted");
            thread::yield_now();
        }
        push_context(&run.service, "after-admission", scene(9, 2));
        finish_plan(second, late);
        let result = run.finish("blocked", OPENING.len());
        assert!(result["reply_text"].is_null());
    }
}
