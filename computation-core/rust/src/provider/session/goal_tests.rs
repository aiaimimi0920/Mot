use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::channel;

fn accept_plan(listener: &TcpListener, mode: &str) -> TcpStream {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => panic!("missing planner request: {e}"),
        }
    };
    // Windows accepts inherit the listener's nonblocking mode. Read the HTTP
    // request with the bounded blocking timeout used by the other fixtures.
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert!(line.starts_with("POST /v1/chat/completions "));
    let mut len = 0;
    loop {
        line.clear();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some((key, value)) = line.split_once(':') {
            if key.eq_ignore_ascii_case("content-length") {
                len = value.trim().parse().unwrap();
            }
        }
    }
    let mut body = vec![0; len];
    reader.read_exact(&mut body).unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert!(body["messages"][1]["content"]
        .as_str()
        .unwrap()
        .contains(mode));
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    stream
}

fn delta(stream: &mut TcpStream, text: &str) {
    let chunk = json!({"choices":[{"delta":{"content":text}}]});
    write!(stream, "data: {chunk}\n\n").unwrap();
    stream.flush().unwrap();
}

fn finish_plan(mut stream: TcpStream, text: &str) {
    delta(&mut stream, text);
    stream.write_all(b"data: [DONE]\n\n").unwrap();
}

fn context(rev: u64, phase: u64, second_ready: bool) -> Value {
    json!({
        "slot_id": "s1",
        "epoch": 2, "rev": rev, "state_brief": {"phase": phase},
        "active_methods": [
            {"method_id": "#01", "actor": "player", "readiness": "ready"},
            {"method_id": "#02", "actor": "player", "readiness": if second_ready {"ready"} else {"staged"}}
        ]
    })
}

fn scripted_goal(effect: Value, verify: bool, staged: bool, noop: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let service = ProviderService::new(ProviderConfig {
        provider_id: "fixture".into(),
        provider_name: "Fixture".into(),
        listen_addr: "127.0.0.1:0".into(),
        api_key: String::new(),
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
    })
    .unwrap();
    let down = service.relay.subscribe_downlink("hub");
    let mut s = tests::make_session("fixture", 0, now_ms());
    s.frozen_scope =
        json!({"allow_chat": true, "permitted_methods": {"#01": ["player"], "#02": ["player"]}});
    s.capabilities = vec![json!({"method_id":"#01"}), json!({"method_id":"#02"})];
    s.endpoint = CoreEndpoint::Relay {
        hub_id: "hub".into(),
        core_token: String::new(),
        relay: Arc::clone(&service.relay),
    };
    service
        .sessions
        .write()
        .unwrap()
        .insert("fixture".into(), Arc::new(Mutex::new(s)));
    let (release, after_first) = channel();
    let planner = std::thread::spawn(move || {
        let mut stream = accept_plan(&listener, "MODE = OPENING");
        if staged {
            delta(&mut stream, r##"{"steps":[["#01","player",{}],"##);
            after_first.recv_timeout(Duration::from_secs(4)).unwrap();
            finish_plan(
                stream,
                r##"["#02","player",{}]],"reply_text":"按计划执行","goal_status":"completed"}"##,
            );
        } else {
            finish_plan(
                stream,
                r##"{"steps":[["#01","player",{}]],"reply_text":"按计划执行","goal_status":"completed"}"##,
            );
        }
        if noop {
            let stream = accept_plan(&listener, "MODE = REPLAN");
            finish_plan(
                stream,
                r##"{"steps":[["#01"]],"reply_text":null,"goal_status":"completed"}"##,
            );
        } else if verify {
            let stream = accept_plan(&listener, "MODE = VERIFY");
            finish_plan(
                stream,
                r#"{"steps":[],"reply_text":"确认完成","goal_status":"completed"}"#,
            );
        }
    });
    let worker_service = Arc::clone(&service);
    let goal = std::thread::spawn(move || {
        worker_service.invoke_session(
            "fixture",
            json!({
                "context": context(7, 1, false), "command": "执行目标", "max_rounds": 2,
            }),
        )
    });
    let deadline = Instant::now() + Duration::from_secs(12);
    let mut chats = Vec::new();
    let mut queues = 0;
    let mut pulls = 0;
    while !goal.is_finished() {
        assert!(Instant::now() < deadline);
        let Ok(raw) = down.recv_timeout(Duration::from_millis(50)) else {
            continue;
        };
        let frame: Value = serde_json::from_str(&raw).unwrap();
        let op = frame["body"]["operation"].as_str().unwrap();
        let payload = &frame["body"]["payload"];
        let result = match op {
            "queue.submit" => {
                queues += 1;
                let expected = if queues == 1 { "#01" } else { "#02" };
                assert_eq!(payload["steps"].as_array().unwrap().len(), 1);
                assert_eq!(payload["steps"][0]["method_id"], expected);
                if queues == 2 {
                    assert_eq!(payload["based_on_rev"], 9);
                }
                if staged && queues == 1 {
                    release.send(()).unwrap();
                }
                json!({
                    "queue_id": payload["queue_id"],
                    "queue_state": "completed",
                    "step_receipts": [{"step_index": 0, "method_id": expected, "actor": "player",
                        "state": "succeeded", "effect_summary": effect}],
                    "latest_context": if noop { context(8, 1, false) } else if queues == 1 { context(8, 2, false) } else { context(10, 3, true) }
                })
            }
            "context.pull" => {
                pulls += 1;
                if noop {
                    context(8, 1, false)
                } else if staged && pulls == 2 {
                    context(9, 2, true)
                } else {
                    context(8, 2, false)
                }
            }
            "chat.send" => {
                let text = payload["text"].as_str().unwrap();
                if !text.starts_with('⚡') {
                    chats.push(text.to_string());
                }
                json!({})
            }
            other => panic!("unexpected operation: {other}"),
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
                        "acceptance": "accepted", "result": result
                    }
                }),
            )
            .unwrap();
    }
    planner.join().unwrap();
    let result = goal.join().unwrap().unwrap();
    assert_eq!(
        result["goal_status"],
        if noop { "blocked" } else { "completed" }
    );
    assert_eq!(
        result["rounds_executed"],
        if verify || noop { 2 } else { 1 }
    );
    assert_eq!(
        result["usage"]["billable_calls"],
        if verify || noop { 2 } else { 1 }
    );
    assert_eq!(queues, if staged { 2 } else { 1 });
    assert_eq!(
        pulls,
        if staged {
            2
        } else if verify || noop {
            1
        } else {
            0
        }
    );
    if noop {
        assert_eq!(
            chats.last().map(String::as_str),
            Some("这一步在相同条件下已无法推进，我先停下。")
        );
        assert!(chats.len() <= 2);
    } else {
        assert_eq!(chats, ["按计划执行"]);
    }
    let session = service.lookup_session("fixture").unwrap();
    let recall = session.lock().unwrap().recall_dialogue(2).unwrap();
    let recall: Value = serde_json::from_str(&recall).unwrap();
    assert_eq!(
        recall["prior_dialogue"][0]["delivered_reply"],
        chats.last().unwrap().as_str()
    );
    assert_eq!(
        recall["prior_dialogue"][0]["goal_status"],
        result["goal_status"]
    );
}

#[test]
fn clean_round_completes_with_one_planner_call() {
    scripted_goal(json!({"changed": true}), false, false, false);
}

#[test]
fn soft_block_runs_one_silent_verification() {
    for effect in [json!({"bumped": true}), json!({"moved": false})] {
        scripted_goal(effect, true, false, false);
    }
}

#[test]
fn streamed_staged_step_waits_for_current_grant_without_extra_planning() {
    scripted_goal(json!({"changed": true}), false, true, false);
}

#[test]
fn settled_noop_escalates_and_blocks_resubmitting_the_same_step() {
    scripted_goal(json!({"changed": false}), false, false, true);
}
