//! Control SSE completion separately from consumer retirement. No change of
//! goal generation or revision is required to abandon a failed round.
use super::*;
use std::io::Write;
use std::net::TcpStream;

fn finish_metered(mut stream: TcpStream, text: &str, tokens: u64) {
    let chunk = json!({
        "choices":[{"delta":{"content":text}}],
        "usage":{"prompt_tokens":tokens,"completion_tokens":3,"total_tokens":tokens+3}
    });
    write!(stream, "data: {chunk}\n\ndata: [DONE]\n\n").unwrap();
    stream.flush().unwrap();
}

fn totals(usage: &UsageMetrics) -> (u64, u64, u64, u64) {
    (
        usage.billable_calls,
        usage.prompt_tokens,
        usage.completion_tokens,
        usage.total_tokens,
    )
}

fn wait_for_retirement(model: &TcpListener, down: &Receiver<String>, busy: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while busy() {
        assert!(
            Instant::now() < deadline,
            "abandoned planner did not retire"
        );
        assert!(
            matches!(model.accept(), Err(e) if e.kind() == io::ErrorKind::WouldBlock),
            "abandoned planner started another model POST"
        );
        if let Ok(msg) = down.recv_timeout(Duration::from_millis(5)) {
            let frame: Value = serde_json::from_str(&msg).unwrap();
            panic!(
                "abandoned planner dispatched {}",
                frame["body"]["operation"]
            );
        }
    }
    assert!(matches!(model.accept(), Err(e) if e.kind() == io::ErrorKind::WouldBlock));
    assert!(down.try_recv().is_err());
}

#[test]
fn late_completion_after_player_replacement_counts_once_without_reopening_activity() {
    let model = listener();
    let (service, session) = fixture(&model);
    session.lock().unwrap().frozen_scope["allow_chat"] = json!(false);
    let down = service.relay.subscribe_downlink("hub");
    let idle = Arc::strong_count(&service.endpoint_negotiation);
    let old = invoke(&service, "旧目标", 7, true);
    let (first, _, _) = accept_request(&model);
    let new = invoke(&service, "新目标", 8, true);
    let (second, _, _) = accept_request(&model);
    let interrupted = old.join().unwrap().unwrap();
    assert_eq!(interrupted["goal_status"], "superseded");
    assert_eq!(interrupted["usage"]["billable_calls"], 0);
    finish_metered(second, NEW_PLAN, 17);
    let fresh = new.join().unwrap().unwrap();
    assert_eq!(fresh["goal_status"], "completed");
    assert_eq!(fresh["usage"]["total_tokens"], 20);
    assert_eq!(service.store.tenant_usage_totals("t1"), (1, 17, 3, 20));
    let before = service.get_activity_since("fixture", 0).unwrap();
    assert_eq!(before["latest_seq"], 2);
    assert_eq!(before["activities"][0]["usage"], interrupted["usage"]);
    assert_eq!(before["activities"][1]["usage"], fresh["usage"]);

    finish_metered(first, HANDOFF, 29);
    wait_for_retirement(&model, &down, || {
        Arc::strong_count(&service.endpoint_negotiation) > idle
    });
    assert_eq!(service.get_activity_since("fixture", 0).unwrap(), before);
    let expected = (2, 46, 6, 52);
    assert_eq!(service.store.tenant_usage_totals("t1"), expected);
    let s = session.lock().unwrap();
    assert_eq!(totals(&s.cumulative_usage), expected);
    assert_eq!(s.last_known_rev, 8);
    assert_eq!(s.active_goals_in_flight, 0);
}

#[derive(Clone, Copy, PartialEq)]
enum Retire {
    BeforeHandoff,
    BeforeQuery,
    DuringQuery,
}

fn retire(when: Retire) {
    let model = listener();
    let (service, session) = fixture(&model);
    let down = service.relay.subscribe_downlink("hub");
    let snapshot = context(7, 0);
    push_context(&service, "baseline", snapshot.clone());
    let mut s = session.lock().unwrap();
    s.active_goal_objective = Some("协助".into());
    s.active_goal_round = 1;
    let planner = Arc::new(GoalPlanner {
        fence: GoalFence::new(&session, s.goal_generation, 2),
        store: Arc::clone(&service.store),
        negotiation: Arc::clone(&service.endpoint_negotiation),
        tenant_id: s.tenant_id.clone(),
        usage: Mutex::new(UsageMetrics::default()),
        ai_override: None,
        capabilities: s.capabilities.clone(),
        frozen_scope: s.frozen_scope.clone(),
        command: s.active_goal_objective.clone(),
    });
    let query = QueryRound {
        endpoint: s.endpoint.clone(),
        session_id: s.g2a_session_id.clone(),
        slot_id: s.slot_id.clone(),
        epoch: 2,
        generation: s.goal_generation,
        session: Arc::clone(&session),
        budget: Arc::new(Mutex::new(QueryBudget::default())),
        total_attempts: Arc::clone(&service.total_context_queries),
        result: Arc::new(Mutex::new(None)),
    };
    drop(s);
    let view = ActiveGoalPromptView {
        goal_id: "fixture-goal".into(),
        objective: "协助".into(),
        round: 1,
        max_rounds: 2,
        max_plan_steps: 16,
        remaining_actions: 16,
        tempo: ThinkingTempo::OpeningImpulse,
        consecutive_stalls: 0,
        plan_summary: String::new(),
        runtime_feedback: None,
        in_flight_steps: Vec::new(),
        queried_cold_slices: None,
    };
    let stream = planner.spawn(
        RoundInput {
            ai: service.current_ai_config(),
            context: snapshot,
            recalled: Vec::new(),
            receipts: GoalHistory::default().snapshot(),
        },
        view,
        true,
        Some(query.clone()),
    );
    let (first, _, _) = accept_request(&model);
    let asks = r##"{"steps":[["#01"]],"goal_status":"continue","context_queries":[{"slice_keys":["one"]},{"slice_keys":["two"]}]}"##;
    let long =
        r##"{"steps":[["#01"],["#01"],["#01"],["#01"],["#01"],["#01"]],"goal_status":"continue"}"##;
    if when == Retire::DuringQuery {
        finish_metered(first, asks, 13);
        let wire = down.recv_timeout(Duration::from_secs(5)).unwrap();
        let frame: Value = serde_json::from_str(&wire).unwrap();
        assert_eq!(frame["body"]["operation"], "context.query");
        drop(stream);
        service
            .relay
            .handle_uplink(
                "hub",
                json!({
                    "kind":"reply","tunnel_req_id":frame["tunnel_req_id"],"reply":{
                        "request_id":frame["body"]["request_id"],
                        "g2a_version":g2a_origin::G2A_WIRE_VERSION,"acceptance":"accepted",
                        "result":{"slot_id":"s1","epoch":2,"slices":{}}
                    }
                }),
            )
            .unwrap();
    } else {
        drop(stream);
        finish_metered(
            first,
            if when == Retire::BeforeHandoff {
                long
            } else {
                asks
            },
            13,
        );
    }
    wait_for_retirement(&model, &down, || Arc::strong_count(&planner) > 1);
    let started = u64::from(when == Retire::DuringQuery);
    assert_eq!(query.total_attempts.load(Ordering::Relaxed), started);
    assert_eq!(query.budget.lock().unwrap().batches, started as usize);
    assert!(query.result.lock().unwrap().is_none());
    assert!(planner.fence.is_planning(), "the goal itself is still live");
    let expected = (1, 13, 3, 16);
    assert_eq!(service.store.tenant_usage_totals("t1"), expected);
    assert_eq!(totals(&session.lock().unwrap().cumulative_usage), expected);
    assert_eq!(totals(&planner.usage.lock().unwrap()), expected);
}

#[test]
fn abandoned_round_cannot_prelaunch_another_billable_request() {
    retire(Retire::BeforeHandoff);
}

#[test]
fn abandoned_round_cannot_reserve_a_query_batch() {
    retire(Retire::BeforeQuery);
}

#[test]
fn retiring_during_query_discards_the_reply_and_stops_before_the_next_rpc() {
    retire(Retire::DuringQuery);
}
