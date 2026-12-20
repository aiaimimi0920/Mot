use super::*;
use std::net::TcpListener;

fn context(rev: u64, phase: u64) -> Value {
    json!({
        "slot_id": "s1",
        "epoch": 2, "rev": rev, "state_brief": {"phase": phase},
        "active_methods": [{"method_id": "#01", "actor": "companion", "readiness": "ready"}],
        "extensions_data": {"org.mot.companion.reaction.v1": {"significant_rev": rev}},
    })
}

#[test]
fn confirmed_queue_stays_in_flight_and_blocks_proactive_planning_until_settlement() {
    confirmed_queue_lifecycle(false, true);
}

#[test]
fn stopped_confirmation_releases_flight_without_accepting_late_receipt() {
    confirmed_queue_lifecycle(true, true);
}

#[test]
fn confirmed_queue_does_not_adopt_another_queues_context() {
    confirmed_queue_lifecycle(false, false);
}

fn confirmed_queue_lifecycle(stop: bool, matching_id: bool) {
    let planner = TcpListener::bind("127.0.0.1:0").unwrap();
    planner.set_nonblocking(true).unwrap();
    let service = ProviderService::new(ProviderConfig {
        provider_id: "fixture".into(),
        provider_name: "Fixture".into(),
        listen_addr: "127.0.0.1:0".into(),
        api_key: String::new(),
        relay_token: String::new(),
        planner_mode: "llm".into(),
        db_path: ":memory:".into(),
        ai: Some(AiEndpointConfig {
            base_url: format!("http://{}/v1", planner.local_addr().unwrap()),
            api_key: String::new(),
            model: "fixture".into(),
            timeout_ms: 5_000,
            request_profile: "minimal".into(),
            api_style: "chat_completions".into(),
        }),
        pricing: Default::default(),
        heartbeat_interval_sec: 5,
        idle_evict_ms: 0,
    })
    .unwrap();
    let down = service.relay.subscribe_downlink("hub");
    let pending = json!({
        "queue_id": "confirmed-companion", "epoch": 2, "based_on_rev": 7,
        "trigger": "player_command", "supersedes": true,
        "steps": [{"method_id": "#01", "actor": "companion", "args": {}}],
    });
    let mut session = tests::make_session("fixture", 1, now_ms());
    session.reaction.enabled = true;
    session.frozen_scope = json!({"allow_chat": true, "permitted_methods": {"#01": ["companion"]}});
    session.capabilities = vec![json!({"method_id": "#01"})];
    session.set_context(&context(7, 0));
    session.pending_confirmation_queue = Some(pending.clone());
    session.endpoint = CoreEndpoint::Relay {
        hub_id: "hub".into(),
        core_token: String::new(),
        relay: Arc::clone(&service.relay),
    };
    let session = Arc::new(Mutex::new(session));
    service
        .sessions
        .write()
        .unwrap()
        .insert("fixture".into(), Arc::clone(&session));
    service
        .g2a_index
        .write()
        .unwrap()
        .insert("g2a-fixture".into(), "fixture".into());
    let confirmation = json!({
        "session_id": "g2a-fixture",
        "queue_id": pending["queue_id"],
        "steps": pending["steps"],
    });
    let confirmation = jcs::parse_strict_json(&confirmation.to_string()).unwrap();
    let digest = jcs::digest_sha256("g2a.confirm.v1", &confirmation).unwrap();
    service.handle_hub_event(
        "hub",
        json!({
            "session_id": "g2a-fixture", "event": "queue.confirmed",
            "payload": {"queue_id": pending["queue_id"], "queue_digest": digest},
        }),
    );
    let raw = down.recv_timeout(Duration::from_secs(3)).unwrap();
    let frame: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(frame["body"]["operation"], "queue.submit");
    assert_eq!(frame["body"]["payload"], pending);
    // The original goal may finish after the player has already confirmed.
    assert_eq!(session.lock().unwrap().active_goals_in_flight, 2);
    drop(ActiveGoalFlightGuard {
        arc_s: Arc::clone(&session),
        generation: 0,
    });
    {
        let session = session.lock().unwrap();
        assert!(session.pending_confirmation_queue.is_none());
        assert_eq!(session.active_goals_in_flight, 1);
        assert_eq!(
            session.confirmation_queue_id.as_deref(),
            Some("confirmed-companion")
        );
    }

    // Keep the accepted queue unsettled while a separately meaningful event arrives.
    service.handle_hub_event(
        "hub",
        json!({
            "session_id": "g2a-fixture", "event": "context.push",
            "event_id": "significant-during-confirmed-queue", "payload": context(8, 1),
        }),
    );
    let quiet_until = Instant::now() + Duration::from_millis(250);
    while Instant::now() < quiet_until {
        assert!(
            down.recv_timeout(Duration::from_millis(25)).is_err(),
            "an unsettled confirmed queue was preempted by a new Core operation"
        );
        match planner.accept() {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            other => panic!("confirmed queue triggered proactive planning: {other:?}"),
        }
    }
    assert_eq!(session.lock().unwrap().active_goals_in_flight, 1);
    if stop {
        service.handle_hub_event(
            "hub",
            json!({
                "session_id": "g2a-fixture", "event": "execution.stopped",
                "payload": {"epoch": 2},
            }),
        );
        assert_eq!(session.lock().unwrap().goal_generation, 1);
    }
    service
        .relay
        .handle_uplink(
            "hub",
            json!({
                "kind": "reply", "tunnel_req_id": frame["tunnel_req_id"],
                "reply": {
                    "request_id": frame["body"]["request_id"],
                    "g2a_version": g2a_origin::G2A_WIRE_VERSION,
                    "acceptance": "accepted",
                    "result": {
                        "queue_id": if matching_id { "confirmed-companion" } else { "other" },
                        "queue_state": "completed", "latest_context": context(9, 2),
                        "step_receipts": [{
                            "step_index": 0, "method_id": "#01", "actor": "companion",
                            "state": "succeeded", "effect_summary": {"changed": true},
                        }],
                    },
                },
            }),
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let session = session.lock().unwrap();
        if session.active_goals_in_flight == 0 {
            assert!(session.active_goal_queue_id.is_none());
            assert!(session.confirmation_queue_id.is_none());
            let expected_rev = if stop || !matching_id { 8 } else { 9 };
            assert_eq!(session.context().unwrap()["rev"], expected_rev);
            assert!(session.activities.is_empty());
            assert_eq!(session.cumulative_usage.billable_calls, 0);
            break;
        }
        drop(session);
        assert!(
            Instant::now() < deadline,
            "confirmed queue did not release its flight guard"
        );
        assert!(
            down.recv_timeout(Duration::from_millis(25)).is_err(),
            "confirmed settlement produced an unexpected Core operation"
        );
    }
    assert!(matches!(
        planner.accept(),
        Err(error) if error.kind() == io::ErrorKind::WouldBlock
    ));
}
