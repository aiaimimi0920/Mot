//! Drive the real planner and Relay with an ordered model / settlement script.
use super::reaction_tests::{accept_request, context, finish_plan, fixture};
use super::*;
use std::{net::TcpListener, thread};

#[path = "goal_recovery_tests.rs"]
mod recovery;

fn scene(rev: u64, phase: u64) -> Value {
    let mut ctx = context(rev, phase);
    ctx["active_methods"] = json!([
        {"method_id":"#01","actor":"companion","readiness":"ready"},
        {"method_id":"#02","actor":"companion","readiness":"ready"},
        {"method_id":"#03","actor":"companion","readiness":"ready"}
    ]);
    ctx
}

fn model() -> (TcpListener, Arc<ProviderService>) {
    let model = TcpListener::bind("127.0.0.1:0").unwrap();
    model.set_nonblocking(true).unwrap();
    let (service, session) = fixture(&model);
    let mut s = session.lock().unwrap();
    s.frozen_scope = json!({"allow_chat":false, "permitted_methods":{
        "#01":["companion"], "#02":["companion"], "#03":["companion"]
    }});
    s.capabilities = ["#01", "#02", "#03"]
        .map(|method| json!({"method_id":method}))
        .to_vec();
    (model, service)
}

fn invoke(service: &Arc<ProviderService>, rounds: usize) -> thread::JoinHandle<Value> {
    let svc = Arc::clone(service);
    thread::spawn(move || {
        svc.invoke_session(
            "fixture",
            json!({
                "context":scene(7, 0), "command":"先到门口再开门",
                "auto_submit":true, "max_rounds":rounds
            }),
        )
        .unwrap()
    })
}

fn reply(service: &ProviderService, frame: &Value, result: Value) {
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

#[derive(Clone, Copy, PartialEq)]
enum Retry {
    ChangedSuffix,
    SameBatch,
    FirstObstructed,
    FailedFirst,
    Stopped,
}

fn replay(retry: Retry) {
    let (model, service) = model();
    let original = service.relay.subscribe_downlink("hub");
    let hard_failure = matches!(retry, Retry::FailedFirst | Retry::Stopped);
    let check_result = retry == Retry::FailedFirst;
    let goal = invoke(&service, if check_result { 3 } else { 2 });
    let (first, _, opening) = accept_request(&model);
    let initial = if hard_failure {
        vec!["#01"]
    } else {
        vec!["#01", "#02"]
    };
    let plan = |ids: &[&str], status: &str| {
        json!({
            "steps": ids.iter().map(|id| json!([id])).collect::<Vec<_>>(),
            "goal_status": status
        })
        .to_string()
    };
    finish_plan(first, &plan(&initial, "continue"));

    let recv = || {
        let msg = original.recv_timeout(Duration::from_secs(5)).unwrap();
        serde_json::from_str::<Value>(&msg).unwrap()
    };
    let submit = recv();
    assert_eq!(submit["body"]["operation"], "queue.submit");
    let payload = &submit["body"]["payload"];
    assert_eq!(payload["based_on_rev"], 7);
    assert_eq!(payload["steps"].as_array().unwrap().len(), initial.len());
    let receipts = |ids: &[&str], failed: bool| {
        ids.iter().enumerate().map(|(i, id)| {
            let blocked = failed || (retry == Retry::FirstObstructed && i == 0);
            json!({
                "step_index":i, "method_id":id, "actor":"companion",
                "state": if failed { "failed" } else { "succeeded" },
                "effect_summary": if blocked { json!({"blocked":true}) } else { json!({"changed":true}) }
            })
        }).collect::<Vec<_>>()
    };
    reply(
        &service,
        &submit,
        json!({
            "queue_id":payload["queue_id"],
            "queue_state": if hard_failure { "failed" } else { "completed" },
            "latest_context":scene(8, 0), "step_receipts":receipts(&initial, hard_failure)
        }),
    );
    let pull = recv();
    assert_eq!(pull["body"]["operation"], "context.pull");
    let phase = u64::from(hard_failure);
    reply(&service, &pull, scene(9, phase));
    let (second, prompt, next) = accept_request(&model);
    assert!(prompt.contains("MODE = REPLAN"));
    assert_eq!(next["player_command"], opening["player_command"]);
    assert_eq!(next["state_brief"]["phase"], phase);
    assert_eq!(
        next["recent_step_outcomes"].as_array().unwrap().len(),
        initial.len()
    );
    if hard_failure {
        assert_eq!(next["recent_step_outcomes"][0]["st"], "failed");
        assert_eq!(next["recent_step_outcomes"][0]["eff"]["blocked"], true);
    }
    if retry == Retry::Stopped {
        service.handle_hub_event(
            "hub",
            json!({
                "session_id":"g2a-fixture","event":"execution.stopped","payload":{"epoch":2}
            }),
        );
    }
    let corrected = match retry {
        Retry::ChangedSuffix | Retry::FirstObstructed => vec!["#01", "#03"],
        Retry::SameBatch => initial.clone(),
        _ => vec!["#03"],
    };
    if check_result {
        finish_plan(
            second,
            r##"{"steps":[["#03"]],"goal_status":"continue","plan_summary":"检查门是否已打开"}"##,
        );
    } else {
        finish_plan(second, &plan(&corrected, "completed"));
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut submitted = Vec::new();
    let mut checked = false;
    while !goal.is_finished() {
        assert!(Instant::now() < deadline, "replan did not settle");
        let Ok(msg) = original.recv_timeout(Duration::from_millis(15)) else {
            continue;
        };
        let frame: Value = serde_json::from_str(&msg).unwrap();
        if check_result && frame["body"]["operation"] == "context.pull" {
            assert!(!checked);
            assert_eq!(submitted, corrected);
            reply(&service, &frame, scene(10, 2));
            let (third, _, state) = accept_request(&model);
            assert_eq!(state["player_command"], "先到门口再开门");
            assert_eq!(state["state_brief"]["phase"], 2);
            assert_eq!(
                state["active_goal"]["previous_plan_summary"],
                "检查门是否已打开"
            );
            assert_eq!(
                state["active_goal"]["remaining_actions"],
                MAX_GOAL_TOTAL_ACTIONS - 2
            );
            assert_eq!(state["active_goal"]["rounds_after_this"], 0);
            assert_eq!(state["recent_step_outcomes"][0]["st"], "failed");
            assert_eq!(state["recent_step_outcomes"][1]["round"], 2);
            assert_eq!(state["recent_step_outcomes"][1]["m"], "#03");
            assert_eq!(state["recent_step_outcomes"][1]["st"], "succeeded");
            finish_plan(third, &plan(&[], "completed"));
            checked = true;
            continue;
        }
        assert_eq!(frame["body"]["operation"], "queue.submit");
        let queue = &frame["body"]["payload"];
        assert_eq!(queue["based_on_rev"], 9);
        assert_ne!(queue["queue_id"], payload["queue_id"]);
        assert_eq!(queue["supersedes"], false);
        for step in queue["steps"].as_array().unwrap() {
            submitted.push(step["method_id"].as_str().unwrap().to_owned());
        }
        reply(
            &service,
            &frame,
            json!({
                "queue_id":queue["queue_id"],
                "queue_state":"completed", "latest_context":scene(10, 2),
                "step_receipts":receipts(&corrected, false)
            }),
        );
    }
    let result = goal.join().unwrap();
    let expected = match retry {
        Retry::SameBatch | Retry::FirstObstructed => "blocked",
        Retry::Stopped => "superseded",
        _ => "completed",
    };
    assert_eq!(result["goal_status"], expected);
    if expected == "completed" {
        assert_eq!(submitted, corrected);
    } else {
        assert!(submitted.is_empty());
    }
    assert_eq!(
        result["step_receipts"].as_array().unwrap().len(),
        initial.len() + submitted.len()
    );
    assert!(original.try_recv().is_err());
    if check_result {
        assert!(checked);
        assert_eq!(result["rounds_executed"], 3);
        assert_eq!(result["usage"]["billable_calls"], 3);
        assert_eq!(opening["active_goal"]["rounds_after_this"], 2);
        assert_eq!(
            opening["active_goal"]["remaining_actions"],
            MAX_GOAL_TOTAL_ACTIONS
        );
        assert_eq!(next["active_goal"]["rounds_after_this"], 1);
        assert_eq!(
            next["active_goal"]["remaining_actions"],
            MAX_GOAL_TOTAL_ACTIONS - 1
        );
        assert_eq!(next["recent_step_outcomes"][0]["round"], 1);
    }
}

#[test]
fn changed_suffix_can_recover_after_a_round_trip() {
    replay(Retry::ChangedSuffix);
}

#[test]
fn identical_round_trip_is_still_blocked() {
    replay(Retry::SameBatch);
}

#[test]
fn directly_obstructed_first_step_cannot_be_retried_with_a_different_suffix() {
    replay(Retry::FirstObstructed);
}

#[test]
fn failed_step_replans_on_fresh_state_with_actual_remaining_budget() {
    replay(Retry::FailedFirst);
}

#[test]
fn stop_during_replanning_retains_receipts_without_submitting_the_correction() {
    replay(Retry::Stopped);
}

#[test]
fn long_goal_keeps_early_evidence_separate_from_recent_receipts_and_the_next_command() {
    let (model, service) = model();
    let down = service.relay.subscribe_downlink("hub");
    let recv = |op: &str| {
        let msg = down.recv_timeout(Duration::from_secs(5)).unwrap();
        let frame: Value = serde_json::from_str(&msg).unwrap();
        assert_eq!(frame["body"]["operation"], op);
        frame
    };
    let goal = invoke(&service, 19);
    let mut seq = 0usize;
    let mut split = Value::Null;
    for round in 1..=18 {
        let (stream, _, data) = accept_request(&model);
        assert_eq!(data["active_goal"]["round"], round);
        if seq <= 32 {
            assert!(data.get("earlier_step_outcomes").is_none());
        } else {
            assert_eq!(seq, 33);
            split = data;
        }
        let failed = round == 2;
        let steps = if failed {
            json!([["#03"]])
        } else {
            json!([["#01"], ["#02"]])
        };
        finish_plan(
            stream,
            &json!({
                "steps":steps, "goal_status":"continue", "plan_summary":"仅计划：领取奖励"
            })
            .to_string(),
        );
        let submit = recv("queue.submit");
        let sent = submit["body"]["payload"]["steps"].as_array().unwrap();
        assert_eq!(sent.len(), if failed { 1 } else { 2 });
        let receipts: Vec<_> = sent
            .iter()
            .enumerate()
            .map(|(index, step)| {
                seq += 1;
                let effect = match seq {
                    1 => json!({"seq":seq,"found":"钥匙"}),
                    2 => json!({"seq":seq,"moved":false}),
                    3 => json!({"seq":seq,"blocked":true}),
                    _ => json!({"seq":seq,"changed":true}),
                };
                json!({"step_index":index, "actor":step["actor"], "method_id":step["method_id"],
                "state":if failed { "failed" } else { "succeeded" }, "effect_summary":effect})
            })
            .collect();
        let mut context = scene(7 + round, round);
        context["earlier_step_outcomes"] = json!({"executed":999});
        reply(
            &service,
            &submit,
            json!({
                "queue_id":submit["body"]["payload"]["queue_id"],
                "queue_state":if failed { "failed" } else { "completed" },
                "latest_context":context, "step_receipts":receipts
            }),
        );
        reply(&service, &recv("context.pull"), context);
    }
    let (last, _, data) = accept_request(&model);
    finish_plan(last, r#"{"steps":[],"goal_status":"completed"}"#);
    let result = goal.join().unwrap();
    assert_eq!(result["goal_status"], "completed");
    assert_eq!(result["step_receipts"].as_array().unwrap().len(), 35);
    assert_eq!(result["usage"]["billable_calls"], 19);
    assert_eq!(
        data["active_goal"]["remaining_actions"],
        MAX_GOAL_TOTAL_ACTIONS - 35
    );
    for (prompt, start) in [(&split, 2), (&data, 4)] {
        let recent = prompt["recent_step_outcomes"].as_array().unwrap();
        assert_eq!(recent.len(), 32);
        for (i, row) in recent.iter().enumerate() {
            assert_eq!(row["eff"]["seq"], start + i);
        }
    }
    let early = &data["earlier_step_outcomes"];
    assert_eq!(
        early["executed"], 1,
        "35 receipts, recent seq 4..35, earlier={early}"
    );
    assert_eq!(early["obstructed"], 1);
    assert_eq!(early["failed"], 1);
    assert_eq!(early["unverified"], 0);
    let first = &early["examples"][0];
    assert_eq!(first["round"], 1);
    assert_eq!(first["m"], "#01");
    assert_eq!(first["eff"]["found"], "钥匙");
    assert_eq!(split["earlier_step_outcomes"]["examples"], json!([first]));
    assert_eq!(early["examples"][1]["result"], "obstructed");
    assert_eq!(early["examples"][2]["m"], "#03");
    assert_eq!(early["examples"][2]["result"], "failed");
    assert!(!early.to_string().contains("领取奖励"));

    // A new objective in this same session must use a current revision.
    let svc = Arc::clone(&service);
    let next = thread::spawn(move || {
        svc.invoke_session(
            "fixture",
            json!({"context":scene(26, 18), "command":"现在原地等我",
                   "auto_submit":true, "max_rounds":1}),
        )
        .unwrap()
    });
    let (stream, _, opening) = accept_request(&model);
    finish_plan(stream, r#"{"steps":[],"goal_status":"completed"}"#);
    assert_eq!(next.join().unwrap()["goal_status"], "completed");
    assert!(opening.get("earlier_step_outcomes").is_none());
    assert!(opening.get("recent_step_outcomes").is_none());
}

#[test]
fn stale_receipt_cannot_skip_verification_or_roll_back_the_planning_scene() {
    let (model, service) = model();
    let down = service.relay.subscribe_downlink("hub");
    let goal = invoke(&service, 2);
    let (first, _, _) = accept_request(&model);
    finish_plan(first, r##"{"steps":[["#01"]],"goal_status":"completed"}"##);
    let msg = down.recv_timeout(Duration::from_secs(5)).unwrap();
    let frame: Value = serde_json::from_str(&msg).unwrap();
    assert_eq!(frame["body"]["operation"], "queue.submit");
    reply(
        &service,
        &frame,
        json!({
            "queue_id":frame["body"]["payload"]["queue_id"],
            "queue_state":"completed","latest_context":scene(6, 99),
            "step_receipts":[{"step_index":0,"actor":"companion","method_id":"#01",
                "state":"succeeded","effect_summary":{"changed":true}}]
        }),
    );
    let (verify, prompt, data) = accept_request(&model);
    finish_plan(verify, r#"{"steps":[],"goal_status":"blocked"}"#);
    assert!(prompt.contains("MODE = VERIFY"));
    assert_eq!(data["state_brief"]["phase"], 0);
    assert_eq!(goal.join().unwrap()["goal_status"], "blocked");
    assert!(down.try_recv().is_err());
}

#[test]
fn last_round_cannot_report_an_unperformed_lookup_as_completed() {
    let (model, service) = model();
    let down = service.relay.subscribe_downlink("hub");
    let goal = invoke(&service, 2);
    let (first, _, _) = accept_request(&model);
    finish_plan(
        first,
        r#"{"steps":[],"goal_status":"continue","handoff":"deliberate"}"#,
    );
    let (last, _, data) = accept_request(&model);
    finish_plan(
        last,
        r#"{"steps":[],"reply_text":"已经查到了","goal_status":"completed","context_queries":[{"slice_keys":["unseen"]}]}"#,
    );
    let result = goal.join().unwrap();
    assert_eq!(result["goal_status"], "blocked");
    assert_ne!(result["reply_text"], "已经查到了");
    assert_eq!(result["context_query_batches"], 0);
    assert_eq!(result["usage"]["billable_calls"], 2);
    assert_eq!(data["active_goal"]["rounds_after_this"], 0);
    assert!(down.try_recv().is_err());
}

#[test]
fn final_lookup_never_broadcasts_a_draft_or_a_premature_reply_with_a_real_submission() {
    let (model, service) = model();
    let session = service.lookup_session("fixture").unwrap();
    session.lock().unwrap().frozen_scope["allow_chat"] = json!(true);
    let down = service.relay.subscribe_downlink("hub");
    let worker = Arc::clone(&service);
    let goal =
        thread::spawn(move || {
            // No player-command reflex: any chat here is a leaked draft or answer.
            worker.invoke_session("fixture", json!({
            "context":scene(7, 0), "trigger":"proactive", "auto_submit":true, "max_rounds":2
        })).unwrap()
        });
    let (first, _, _) = accept_request(&model);
    finish_plan(
        first,
        r#"{"steps":[],"reply_text":"我先查一下","goal_status":"continue"}"#,
    );
    let (last, _, _) = accept_request(&model);
    finish_plan(
        last,
        r##"{"steps":[["#01"]],"reply_text":"已查到","goal_status":"completed","context_queries":[{"slice_keys":["unseen"]}],"memory_note":"已核实"}"##,
    );
    let mut queues = 0;
    let mut chat = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !goal.is_finished() {
        assert!(Instant::now() < deadline);
        let Ok(msg) = down.recv_timeout(Duration::from_millis(15)) else {
            continue;
        };
        let frame: Value = serde_json::from_str(&msg).unwrap();
        let result = match frame["body"]["operation"].as_str().unwrap() {
            "queue.submit" => {
                queues += 1;
                assert_eq!(frame["body"]["payload"]["steps"][0]["method_id"], "#01");
                json!({
                    "queue_id":frame["body"]["payload"]["queue_id"],
                    "queue_state":"completed", "latest_context":scene(8, 1),
                    "step_receipts":[{"step_index":0,"method_id":"#01","actor":"companion",
                        "state":"succeeded","effect_summary":{"changed":true}}]
                })
            }
            "chat.send" => {
                chat.push(frame["body"]["payload"]["text"].clone());
                json!({})
            }
            op => panic!("unexpected operation: {op}"),
        };
        reply(&service, &frame, result);
    }
    let result = goal.join().unwrap();
    assert_eq!(queues, 1);
    assert!(chat.is_empty(), "leaked: {chat:?}");
    assert_eq!(result["step_receipts"].as_array().unwrap().len(), 1);
    assert_eq!(result["goal_status"], "blocked");
    assert_eq!(result["intent_summary"], "goal_lookup_budget_exhausted");
    assert_eq!(result["reply_text"], Value::Null);
    assert_eq!(result["chat_delivered"], false);
    assert_eq!(result["usage"]["billable_calls"], 2);
}
