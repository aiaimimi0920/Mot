//! Scripted SSE and Relay, including Hub's aborted queue after a failed step.
use super::*;

#[path = "goal_settlement_tests.rs"]
mod settlement;

#[path = "goal_handoff_tests.rs"]
mod handoff;

#[path = "goal_dispatch_tests.rs"]
mod dispatch;

struct Replay {
    service: Arc<ProviderService>,
    model: TcpListener,
    down: Receiver<String>,
    goal: thread::JoinHandle<Value>,
}

impl Replay {
    fn start(rounds: usize) -> Self {
        let (model, service) = model();
        let down = service.relay.subscribe_downlink("hub");
        let goal = invoke(&service, rounds);
        Self {
            service,
            model,
            down,
            goal,
        }
    }

    fn recv(&self, operation: &str) -> Value {
        let msg = self.down.recv_timeout(Duration::from_secs(5)).unwrap();
        let frame: Value = serde_json::from_str(&msg).unwrap();
        assert_eq!(frame["body"]["operation"], operation);
        frame
    }

    fn plan(&self, ids: &[&str], status: &str) -> Value {
        let (stream, _, data) = accept_request(&self.model);
        let steps = ids.iter().map(|id| json!([id])).collect::<Vec<_>>();
        finish_plan(
            stream,
            &json!({"steps":steps,"goal_status":status}).to_string(),
        );
        data
    }

    fn settle(&self, ids: &[&str], failed: Option<usize>, context: Value) {
        let frame = self.recv("queue.submit");
        self.ack(&frame, ids, failed, context);
    }

    fn ack(&self, frame: &Value, ids: &[&str], failed: Option<usize>, context: Value) {
        let sent = frame["body"]["payload"]["steps"].as_array().unwrap();
        let actual: Vec<_> = sent
            .iter()
            .map(|s| s["method_id"].as_str().unwrap())
            .collect();
        assert_eq!(actual, ids);
        let receipts: Vec<_> = sent
            .iter()
            .enumerate()
            .rev()
            .map(|(i, step)| {
                let state = match failed {
                    Some(index) if i == index => "failed",
                    Some(index) if i > index => "aborted",
                    _ => "succeeded",
                };
                json!({"step_index":i, "actor":step["actor"], "method_id":step["method_id"],
                "state":state, "effect_summary":{"changed":state=="succeeded"}})
            })
            .collect();
        reply(
            &self.service,
            frame,
            json!({
                "queue_id":frame["body"]["payload"]["queue_id"],
                "queue_state":if failed.is_some() { "aborted" } else { "completed" },
                "step_receipts":receipts, "latest_context":context
            }),
        );
    }

    fn fail(&self, ids: &[&str], failed: usize, next: Value) {
        self.plan(ids, "continue");
        self.settle(ids, Some(failed), scene(8, 0));
        reply(&self.service, &self.recv("context.pull"), next);
    }

    fn finish(self, status: &str, dispatched: usize) -> Value {
        self.finish_with_receipts(status, dispatched, dispatched)
    }

    fn finish_with_receipts(self, status: &str, dispatched: usize, receipts: usize) -> Value {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !self.goal.is_finished() {
            assert!(Instant::now() < deadline, "goal did not terminate");
            if let Ok(msg) = self.down.recv_timeout(Duration::from_millis(10)) {
                let frame: Value = serde_json::from_str(&msg).unwrap();
                panic!("unexpected dispatch: {}", frame["body"]["payload"]["steps"]);
            }
        }
        assert!(self.down.try_recv().is_err());
        let result = self.goal.join().unwrap();
        assert_eq!(result["goal_status"], status);
        assert_eq!(result["steps"].as_array().unwrap().len(), dispatched);
        assert_eq!(result["step_receipts"].as_array().unwrap().len(), receipts);
        result
    }
}

#[test]
fn live_handoff_overlaps_the_queue_and_is_consumed_exactly_once() {
    let run = Replay::start(2);
    let ids = ["#01", "#02", "#03", "#01", "#02", "#03"];
    run.plan(&ids, "continue");
    // The next POST must arrive before the first queue is acknowledged.
    let (second, _, data) = accept_request(&run.model);
    let active = &data["active_goal"];
    assert_eq!(active["round"], 2);
    assert_eq!(
        active["remaining_actions"],
        MAX_GOAL_TOTAL_ACTIONS - ids.len()
    );
    assert_eq!(
        active["in_flight_executing_steps"]
            .as_array()
            .unwrap()
            .len(),
        ids.len()
    );
    run.settle(&ids, None, scene(8, 1));
    reply(&run.service, &run.recv("context.pull"), scene(8, 1));
    finish_plan(second, r#"{"steps":[],"goal_status":"completed"}"#);
    let svc = Arc::clone(&run.service);
    let goal = run.finish("completed", ids.len());
    let usage = &goal["usage"];
    assert_eq!(usage["billable_calls"], 2);
    let s = svc.lookup_session("fixture").unwrap();
    let activity = svc.get_activity_since("fixture", 0).unwrap();
    assert_eq!(activity["activities"][0]["usage"], *usage);
    assert_eq!(s.lock().unwrap().cumulative_usage.to_json(), *usage);
    let (calls, prompt, completion, total) = svc.store.tenant_usage_totals("t1");
    assert_eq!(calls, 2);
    assert_eq!(usage["prompt_tokens"], prompt);
    assert_eq!(usage["completion_tokens"], completion);
    assert_eq!(usage["total_tokens"], total);
}

#[test]
fn late_opening_cannot_take_the_corrective_rounds_lookup() {
    use std::io::Write;
    let run = Replay::start(3);
    let (mut first, _, _) = accept_request(&run.model);
    let part = json!({"choices":[{"delta":{"content":r##"{"steps":[["#01"],"##}}]});
    write!(first, "data: {part}\n\n").unwrap();
    first.flush().unwrap();
    run.settle(&["#01"], Some(0), scene(7, 0));
    reply(&run.service, &run.recv("context.pull"), scene(7, 0));
    let (second, prompt, _) = accept_request(&run.model);
    assert!(prompt.contains("MODE = REPLAN"));

    // The first worker still owns a QueryRound. Keep the second POST open
    // until that worker releases it, rather than relying on a quiet period.
    let attempts = &run.service.total_context_queries;
    let owners = Arc::strong_count(attempts);
    finish_plan(
        first,
        r##"["#02"]],"goal_status":"continue","context_queries":[{"slice_keys":["gate"]}]}"##,
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while Arc::strong_count(attempts) >= owners {
        assert!(Instant::now() < deadline, "opening did not retire");
        assert!(
            matches!(
                run.down.recv_timeout(Duration::from_millis(5)),
                Err(RecvTimeoutError::Timeout)
            ),
            "retired opening dispatched the lookup"
        );
    }
    assert_eq!(attempts.load(Ordering::Relaxed), 0);
    finish_plan(
        second,
        r#"{"steps":[],"goal_status":"continue","context_queries":[{"slice_keys":["gate"]}]}"#,
    );
    reply(
        &run.service,
        &run.recv("context.query"),
        json!({
            "slot_id":"s1", "epoch":2, "slices":{"gate":{"entries":[{"id":"gate-key"}]}}
        }),
    );
    let final_prompt = run.plan(&[], "blocked");
    assert_eq!(
        final_prompt["queried_cold_slices"]["gate"]["entries"][0]["id"],
        "gate-key"
    );
    assert_eq!(attempts.load(Ordering::Relaxed), 1);
    let result = run.finish("blocked", 1);
    assert_eq!(result["context_query_batches"], 1);
    assert_eq!(result["usage"]["billable_calls"], 3);
}

#[test]
fn failed_second_step_cannot_be_replayed_with_a_new_suffix_or_reordered_grants() {
    let run = Replay::start(2);
    let mut next = scene(9, 0);
    next["active_methods"].as_array_mut().unwrap().reverse();
    run.fail(&["#01", "#02"], 1, next);
    run.plan(&["#01", "#02", "#03"], "completed");
    run.finish("blocked", 2);
}

#[test]
fn alternative_is_checked_before_submitting_its_dependent_tail() {
    let run = Replay::start(2);
    run.fail(&["#01", "#02"], 1, scene(9, 0));
    let data = run.plan(&["#01", "#03", "#02"], "completed");
    assert!(data["active_goal"]["runtime_feedback"]
        .as_str()
        .unwrap()
        .contains("第 2 步失败"));
    run.settle(&["#01", "#03"], None, scene(10, 1));
    run.settle(&["#02"], None, scene(11, 2));
    let result = run.finish("completed", 5);
    assert_eq!(
        data["active_goal"]["remaining_actions"],
        MAX_GOAL_TOTAL_ACTIONS - 2
    );
    assert_eq!(result["usage"]["billable_calls"], 2);
}

#[test]
fn split_sse_cannot_sneak_a_failed_prefix_past_the_guard() {
    use std::io::Write;
    let run = Replay::start(2);
    run.fail(&["#01", "#02"], 1, scene(9, 0));
    let (mut stream, _, _) = accept_request(&run.model);
    let part = json!({"choices":[{"delta":{"content":r##"{"steps":[["#01"],"##}}]});
    write!(stream, "data: {part}\n\n").unwrap();
    stream.flush().unwrap();
    // Longer than the open-stream coalescing window: the shared start alone
    // cannot establish that a different route is being proposed.
    assert!(matches!(
        run.down.recv_timeout(Duration::from_millis(150)),
        Err(RecvTimeoutError::Timeout)
    ));
    finish_plan(stream, r##"["#02"],["#03"]],"goal_status":"completed"}"##);
    run.finish("blocked", 2);
}

#[test]
fn rejected_retry_costs_no_actions_and_leaves_one_chance_to_change_course() {
    let run = Replay::start(3);
    run.fail(&["#01", "#02"], 1, scene(9, 0));
    run.plan(&["#01", "#02"], "continue");
    let data = run.plan(&["#03"], "completed");
    assert_eq!(
        data["active_goal"]["remaining_actions"],
        MAX_GOAL_TOTAL_ACTIONS - 2
    );
    assert_eq!(data["recent_step_outcomes"].as_array().unwrap().len(), 2);
    run.settle(&["#03"], None, scene(10, 1));
    run.finish("completed", 3);
}

#[test]
fn unverified_or_obstructed_detour_drops_the_tail_even_when_the_scene_changes() {
    for unverified in [true, false] {
        let run = Replay::start(2);
        run.fail(&["#01"], 0, scene(9, 0));
        run.plan(&["#02", "#03"], "completed");
        let frame = run.recv("queue.submit");
        let steps = frame["body"]["payload"]["steps"].as_array().unwrap();
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0]["method_id"], "#02");
        let receipts = if unverified {
            json!([])
        } else {
            json!([{"actor":"companion","method_id":"#02","step_index":0,
                    "state":"succeeded","effect_summary":{"blocked":true}}])
        };
        reply(
            &run.service,
            &frame,
            json!({
                "queue_id":frame["body"]["payload"]["queue_id"],
                "queue_state":"completed", "step_receipts":receipts, "latest_context":scene(10, 1)
            }),
        );
        run.finish_with_receipts("blocked", 2, if unverified { 1 } else { 2 });
    }
}

#[test]
fn no_dependent_action_after_the_new_scene_revokes_its_grant() {
    let run = Replay::start(3);
    run.fail(&["#01"], 0, scene(9, 0));
    run.plan(&["#02", "#03"], "completed");
    let mut locked = scene(10, 1);
    locked["active_methods"].as_array_mut().unwrap().pop();
    run.settle(&["#02"], None, locked.clone());
    reply(&run.service, &run.recv("context.pull"), locked);
    let data = run.plan(&[], "blocked");
    assert_eq!(
        data["active_goal"]["remaining_actions"],
        MAX_GOAL_TOTAL_ACTIONS - 2
    );
    run.finish("blocked", 2);
}

#[test]
fn corrective_reply_is_published_only_after_the_remaining_steps_settle() {
    for tail_fails in [true, false] {
        let (model, service) = model();
        service
            .lookup_session("fixture")
            .unwrap()
            .lock()
            .unwrap()
            .frozen_scope["allow_chat"] = json!(true);
        let down = service.relay.subscribe_downlink("hub");
        let svc = Arc::clone(&service);
        // No command reflex. Any chat before both settlements is premature.
        let goal =
            thread::spawn(move || {
                svc.invoke_session("fixture", json!({
                "context":scene(7, 0), "trigger":"proactive", "auto_submit":true, "max_rounds":2
            })).unwrap()
            });
        let run = Replay {
            service,
            model,
            down,
            goal,
        };
        run.fail(&["#01"], 0, scene(9, 0));
        let (stream, _, _) = accept_request(&run.model);
        finish_plan(
            stream,
            r##"{"steps":[["#02"],["#03"]],"reply_text":"门已经打开了","goal_status":"completed"}"##,
        );
        run.settle(&["#02"], None, scene(10, 1));
        run.settle(&["#03"], tail_fails.then_some(0), scene(11, 2));
        if tail_fails {
            let result = run.finish("blocked", 3);
            assert_eq!(result["reply_text"], Value::Null);
            assert_eq!(result["chat_delivered"], false);
        } else {
            let chat = run.recv("chat.send");
            assert_eq!(chat["body"]["payload"]["text"], "门已经打开了");
            reply(&run.service, &chat, json!({}));
            let result = run.finish("completed", 3);
            assert_eq!(result["chat_delivered"], true);
        }
    }
}

#[test]
fn changed_grants_allow_a_fresh_attempt_even_when_the_brief_did_not_change() {
    let run = Replay::start(2);
    let mut next = scene(9, 0);
    next["active_methods"][0]["targets"] = json!([{"target_id":"gate","readiness":"ready"}]);
    run.fail(&["#01"], 0, next);
    run.plan(&["#01"], "completed");
    run.settle(&["#01"], None, scene(10, 1));
    run.finish("completed", 2);
}
