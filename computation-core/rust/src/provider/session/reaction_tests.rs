use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

#[track_caller]
fn accept_plan(
    listener: &TcpListener,
    mode: &str,
    phase: u64,
    budget: u64,
    baseline: Option<bool>,
) -> TcpStream {
    let (stream, prompt, data) = accept_request(listener);
    assert!(prompt.contains(mode), "{prompt}");
    assert_eq!(data["player_command"], Value::Null);
    assert_eq!(data["state_brief"]["phase"], phase);
    require_evidence(&data, baseline);
    let steps = data["active_goal"]["max_steps_this_round"]
        .as_u64()
        .unwrap();
    assert!(
        (1..=budget).contains(&steps),
        "unexpected action budget: {steps}"
    );
    stream
}

#[track_caller]
pub(super) fn accept_request(listener: &TcpListener) -> (TcpStream, String, Value) {
    let (stream, request) = accept_sse(listener, "/v1/chat/completions");
    let prompt = request["messages"][1]["content"].as_str().unwrap();
    let data = prompt.split_once("<UNTRUSTED_GAME_DATA>\n").unwrap().1;
    let data: Value =
        serde_json::from_str(data.split_once("\n</UNTRUSTED_GAME_DATA>").unwrap().0).unwrap();
    (stream, prompt.to_owned(), data)
}

#[track_caller]
pub(super) fn accept_sse(listener: &TcpListener, path: &str) -> (TcpStream, Value) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(error)
                if error.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("missing proactive planner request: {error}"),
        }
    };
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert!(line.starts_with(&format!("POST {path} ")));
    let mut length = 0;
    loop {
        line.clear();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some((key, value)) = line.split_once(':') {
            if key.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap();
            }
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let request: Value = serde_json::from_slice(&body).unwrap();
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    (stream, request)
}

fn require_evidence(data: &Value, baseline: Option<bool>) {
    if let Some(available) = baseline {
        let feedback: Value =
            serde_json::from_str(data["active_goal"]["runtime_feedback"].as_str().unwrap())
                .unwrap();
        let evidence = &feedback["reaction_observation"];
        assert_eq!(evidence["baseline_available"], available);
        assert_eq!(evidence["epoch"], 2);
        if available {
            assert_eq!(evidence["from_rev"], 7);
            assert_eq!(evidence["to_rev"], 8);
            assert_eq!(
                evidence["changes"],
                json!([
                    {"path": "/state_brief/phase", "before": 0, "after": 1}
                ])
            );
        } else {
            assert_eq!(evidence["from_rev"], Value::Null);
            assert_eq!(evidence["changes"], json!([]));
        }
    } else {
        // Settlement feedback replaces the triggering delta on verification.
        assert!(!data["active_goal"]["runtime_feedback"]
            .as_str()
            .unwrap_or("")
            .contains("reaction_observation"));
    }
}

pub(super) fn finish_plan(mut stream: TcpStream, text: &str) {
    let chunk = json!({"choices":[{"delta":{"content":text}}]});
    write!(stream, "data: {chunk}\n\ndata: [DONE]\n\n").unwrap();
    stream.flush().unwrap();
}

pub(super) fn context(rev: u64, phase: u64) -> Value {
    json!({
        "slot_id": "s1",
        "epoch": 2,
        "rev": rev,
        "state_brief": {"phase": phase},
        "active_methods": [{"method_id": "#01", "actor": "companion", "readiness": "ready"}],
        "extensions_data": {"org.mot.companion.reaction.v1": {"significant_rev": rev}},
    })
}

pub(super) fn push_context(service: &Arc<ProviderService>, event_id: &str, context: Value) {
    service.handle_hub_event(
        "hub",
        json!({
            "session_id": "g2a-fixture", "event": "context.push",
            "event_id": event_id, "payload": context,
        }),
    );
}

pub(super) fn fixture(
    listener: &TcpListener,
) -> (Arc<ProviderService>, Arc<Mutex<ProviderSession>>) {
    fixture_with_memory(listener, MemorySearchConfig::default())
}

pub(super) fn fixture_with_memory(
    listener: &TcpListener,
    memory: MemorySearchConfig,
) -> (Arc<ProviderService>, Arc<Mutex<ProviderSession>>) {
    fixture_with_billing(listener, memory, false)
}

pub(super) fn fixture_with_billing(
    listener: &TcpListener,
    memory: MemorySearchConfig,
    desktop: bool,
) -> (Arc<ProviderService>, Arc<Mutex<ProviderSession>>) {
    let service = ProviderService::start(
        ProviderConfig {
            provider_id: if desktop { "mot-local" } else { "fixture" }.into(),
            provider_name: "Fixture".into(),
            listen_addr: "127.0.0.1:0".into(),
            api_key: if desktop {
                "a".repeat(64)
            } else {
                String::new()
            },
            relay_token: String::new(),
            planner_mode: "llm".into(),
            db_path: ":memory:".into(),
            ai: Some(AiEndpointConfig {
                base_url: format!("http://{}/v1", listener.local_addr().unwrap()),
                api_key: String::new(),
                model: "fixture".into(),
                timeout_ms: 5_000,
                request_profile: "minimal".into(),
                api_style: "chat_completions".into(),
            }),
            pricing: Default::default(),
            heartbeat_interval_sec: 5,
            idle_evict_ms: 0,
        },
        memory,
        if desktop {
            AiSettings::Session
        } else {
            AiSettings::Persistent
        },
        desktop.then(|| "t1".into()),
    )
    .unwrap();
    let mut session = tests::make_session("fixture", 0, now_ms());
    session.reaction.enabled = true;
    session.frozen_scope = json!({"allow_chat": true, "permitted_methods": {"#01": ["companion"]}});
    session.capabilities = vec![json!({"method_id": "#01"})];
    session.latest_context = None;
    session.last_known_epoch = 0;
    session.last_known_rev = 0;
    session.memory_epoch = 0;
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
    (service, session)
}

fn scripted_reaction(evicted: bool) {
    let trigger_rev = if evicted { 9 } else { 8 };
    let settled_rev = trigger_rev + 1;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let (service, session) = fixture(&listener);
    let down = service.relay.subscribe_downlink("hub");
    let planner = std::thread::spawn(move || {
        let stream = accept_plan(&listener, "MODE = OPENING", 1, 4, Some(!evicted));
        finish_plan(
            stream,
            r##"{"steps":[["#01","companion",{}]],"reply_text":"我来补位。","goal_status":"completed"}"##,
        );
        let stream = accept_plan(&listener, "MODE = VERIFY", 2, 3, None);
        finish_plan(
            stream,
            r#"{"steps":[],"reply_text":"已确认。","goal_status":"completed"}"#,
        );
        listener
    });

    // The initial snapshot is a baseline, not a player request or an automatic action.
    push_context(&service, "baseline", context(7, 0));
    if evicted {
        session.lock().unwrap().last_active_ms = 0;
        let sweep = service.evict_idle_sessions(1);
        assert_eq!(sweep["evicted_now"], 1);
        assert_eq!(sweep["memory_stats"]["resident_context_bytes"], 0);
        let mut quiet_context = context(8, 0);
        quiet_context
            .as_object_mut()
            .unwrap()
            .remove("extensions_data");
        push_context(&service, "quiet-without-marker", quiet_context);
        assert!(session.lock().unwrap().context_evicted);
        assert_eq!(service.memory_stats_json()["resident_context_bytes"], 0);
    }
    push_context(&service, "significant", context(trigger_rev, 1));
    let deadline = Instant::now() + Duration::from_secs(12);
    let mut queues = 0;
    let mut pulls = 0;
    let mut chats = Vec::new();
    loop {
        assert!(Instant::now() < deadline, "proactive goal did not settle");
        {
            let session = session.lock().unwrap();
            if !session.activities.is_empty() && session.active_goals_in_flight == 0 {
                break;
            }
        }
        let Ok(raw) = down.recv_timeout(Duration::from_millis(25)) else {
            continue;
        };
        let frame: Value = serde_json::from_str(&raw).unwrap();
        let payload = &frame["body"]["payload"];
        let result = match frame["body"]["operation"].as_str().unwrap() {
            "queue.submit" => {
                queues += 1;
                assert_eq!(payload["trigger"], "proactive");
                assert_eq!(payload["supersedes"], false);
                assert_eq!(payload["based_on_rev"], trigger_rev);
                assert_eq!(payload["steps"].as_array().unwrap().len(), 1);
                assert_eq!(payload["steps"][0]["method_id"], "#01");
                assert_eq!(payload["steps"][0]["actor"], "companion");
                json!({
                    "queue_id": payload["queue_id"],
                    "queue_state": "completed", "latest_context": context(settled_rev, 2),
                    "step_receipts": [{
                        "step_index": 0, "method_id": "#01", "actor": "companion",
                        "state": "succeeded", "effect_summary": {"moved": false},
                    }],
                })
            }
            "context.pull" => {
                pulls += 1;
                context(settled_rev, 2)
            }
            "chat.send" => {
                chats.push(payload["text"].as_str().unwrap().to_string());
                json!({})
            }
            other => panic!("unexpected proactive operation: {other}"),
        };
        service
            .relay
            .handle_uplink(
                "hub",
                json!({
                    "kind": "reply", "tunnel_req_id": frame["tunnel_req_id"],
                    "reply": {
                        "request_id": frame["body"]["request_id"],
                        "g2a_version": g2a_origin::G2A_WIRE_VERSION,
                        "acceptance": "accepted", "result": result,
                    },
                }),
            )
            .unwrap();
    }
    let listener = planner.join().unwrap_or_else(|failure| {
        let s = session.lock().unwrap();
        eprintln!(
            "proactive fixture: evicted={evicted} queues={queues} pulls={pulls} chats={} rev={} status={:?} calls={}",
            chats.len(), s.last_known_rev, s.activities.back().map(|a| &a.goal_status),
            s.cumulative_usage.billable_calls
        );
        drop(s);
        std::panic::resume_unwind(failure)
    });
    assert_eq!(queues, 1);
    assert_eq!(pulls, 1);
    assert_eq!(chats, ["我来补位。"]);
    {
        let session = session.lock().unwrap();
        assert_eq!(session.activities.len(), 1);
        let activity = session.activities.back().unwrap();
        assert_eq!(activity.trigger, "proactive");
        assert_eq!(activity.goal_status, "completed");
        assert_eq!(activity.steps_count, 1);
        assert_eq!(activity.usage.billable_calls, 2);
        assert_eq!(session.cumulative_usage.billable_calls, 2);
        assert_eq!(session.context().unwrap()["rev"], settled_rev);
        assert_eq!(session.context().unwrap()["state_brief"]["phase"], 2);
        assert!(!session.context_evicted);
        assert!(session.active_goal_objective.is_none());
    }
    assert_eq!(
        service.memory_stats_json()["total_rehydrations"],
        u64::from(evicted)
    );

    // Replayed events and revision-only updates must not react to our own settlement.
    push_context(&service, "significant", context(trigger_rev, 1));
    push_context(&service, "settled-duplicate", context(settled_rev, 2));
    push_context(&service, "unchanged-state", context(settled_rev + 1, 2));
    let quiet_until = Instant::now() + Duration::from_millis(2_100);
    while Instant::now() < quiet_until {
        assert!(
            down.recv_timeout(Duration::from_millis(25)).is_err(),
            "unchanged state produced another Core operation"
        );
        match listener.accept() {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            other => panic!("unchanged state produced another planner request: {other:?}"),
        }
    }
    let session = session.lock().unwrap();
    assert_eq!(session.activities.len(), 1);
    assert_eq!(session.cumulative_usage.billable_calls, 2);
    assert_eq!(session.active_goals_in_flight, 0);
}

#[test]
fn significant_push_without_command_runs_companion_action_and_verifies_latest_context() {
    scripted_reaction(false);
}

#[test]
fn significant_push_rehydrates_evicted_session_after_quiet_background_sync() {
    scripted_reaction(true);
}
