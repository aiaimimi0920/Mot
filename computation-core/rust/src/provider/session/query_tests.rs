use super::super::reaction_tests::{context, fixture, push_context};
use super::*;
use serde_json::json;
use std::net::TcpListener;
use std::time::Duration;

#[test]
fn query_failure_is_not_an_empty_success_and_preserves_partial_results() {
    for mode in [
        "rejected",
        "wrong_epoch",
        "wrong_slot",
        "malformed",
        "empty",
        "partial",
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let (service, session) = fixture(&listener);
        push_context(&service, "baseline", context(7, 0));
        session.lock().unwrap().active_goal_objective = Some("inspect".into());
        let down = service.relay.subscribe_downlink("hub");
        let s = session.lock().unwrap();
        let round = QueryRound {
            endpoint: s.endpoint.clone(),
            session_id: s.g2a_session_id.clone(),
            slot_id: s.slot_id.clone(),
            epoch: 2,
            generation: s.goal_generation,
            session: Arc::clone(&session),
            budget: Arc::new(Mutex::new(QueryBudget::default())),
            total_attempts: Arc::new(AtomicU64::new(0)),
            result: Arc::new(Mutex::new(None)),
        };
        drop(s);
        let specs: Vec<_> = (0..if mode == "partial" { 2 } else { 1 })
            .map(|i| ContextQuerySpec {
                slice_keys: vec![format!("slice-{i}")],
                ..Default::default()
            })
            .collect();
        let worker_round = round.clone();
        let worker_specs = specs.clone();
        let worker = std::thread::spawn(move || worker_round.take_or_run(&worker_specs));
        for i in 0..specs.len() {
            let raw = down.recv_timeout(Duration::from_secs(3)).unwrap();
            let frame: Value = serde_json::from_str(&raw).unwrap();
            assert_eq!(frame["body"]["operation"], "context.query");
            let mut result = json!({"slot_id": round.slot_id, "epoch": 2, "slices": {}});
            match mode {
                "wrong_epoch" => result["epoch"] = json!(3),
                "wrong_slot" => result["slot_id"] = json!("other-slot"),
                "malformed" => result["slices"] = Value::Null,
                "partial" if i == 0 => {
                    result["slices"] = json!({"slice-0": {"entries": [{"id": "known"}]}})
                }
                _ => {}
            }
            let mut reply = json!({
                "request_id": frame["body"]["request_id"],
                "g2a_version": g2a_origin::G2A_WIRE_VERSION,
                "acceptance": "accepted", "result": result
            });
            if mode == "rejected" || (mode == "partial" && i == 1) {
                reply["acceptance"] = json!("rejected");
                reply["error"] =
                    json!({"code": "unavailable", "message": "private endpoint detail"});
            }
            service
                .relay
                .handle_uplink(
                    "hub",
                    json!({
                        "kind": "reply", "tunnel_req_id": frame["tunnel_req_id"], "reply": reply
                    }),
                )
                .unwrap();
        }
        let result = worker.join().unwrap();
        assert!(result.started);
        assert_eq!(result.failed, usize::from(mode != "empty"), "{mode}");
        assert_eq!(result.slices.contains_key("slice-0"), mode == "partial");
        let feedback = result.feedback(false);
        assert_eq!(feedback.contains("失败"), mode != "empty");
        assert!(!feedback.contains("private endpoint"));
        assert!(
            !round.take_or_run(&specs).started,
            "same query must not loop"
        );
        assert!(down.try_recv().is_err());
    }
}

#[test]
fn query_success_feedback_does_not_claim_action_success() {
    let result = QueryResult {
        started: true,
        slices: json!({"facts": {"entries": [{"id": "known"}]}})
            .as_object()
            .unwrap()
            .clone(),
        failed: 0,
    };
    assert!(result.feedback(true).contains("不把查询成功当作动作成功"));
    assert!(result.feedback(false).contains("已确认的事实"));
}
