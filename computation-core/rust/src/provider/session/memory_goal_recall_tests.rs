use super::*;
use std::sync::mpsc::Receiver;

const RERANKED: &str = "封印线索 10";
const OTHER_SCOPE: &str = "UNAUTHORIZED_SEAL_CLUE";

fn reply_to(
    service: &ProviderService,
    receiver: &Receiver<String>,
    expected: &str,
    mut result: Value,
) {
    let wire = receiver.recv_timeout(Duration::from_secs(3)).unwrap();
    let request: Value = serde_json::from_str(&wire).unwrap();
    assert_eq!(request["body"]["operation"], expected);
    if expected == "queue.submit" {
        result["queue_id"] = request["body"]["payload"]["queue_id"].clone();
    }
    service
        .relay
        .handle_uplink(
            "hub",
            json!({
                "kind":"reply", "tunnel_req_id":request["tunnel_req_id"],
                "reply":{
                    "request_id":request["body"]["request_id"],
                    "g2a_version":g2a_origin::G2A_WIRE_VERSION,
                    "acceptance":"accepted", "result":result
                }
            }),
        )
        .unwrap();
}

fn prompt_contains(data: &Value, clue: &str) -> bool {
    let rows = data["recalled_memories"].as_array().unwrap();
    assert!(rows.len() <= 24);
    rows.iter().any(|row| row.as_str().unwrap().contains(clue))
}

fn two_round_goal(revoke_archive: bool, early_handoff: bool) -> [bool; 4] {
    let planner = TcpListener::bind("127.0.0.1:0").unwrap();
    planner.set_nonblocking(true).unwrap();
    let remote = TcpListener::bind("127.0.0.1:0").unwrap();
    remote.set_nonblocking(true).unwrap();
    let cfg = MemorySearchConfig::cohere(
        &format!("http://{}", remote.local_addr().unwrap()),
        "fixture-memory-key".into(),
        "fixture-embed",
        "fixture-rerank",
    )
    .unwrap();
    let (service, session) = fixture_with_memory(&planner, cfg);
    let ns = {
        let mut session = session.lock().unwrap();
        session.frozen_scope["allow_chat"] = json!(false);
        session.namespace.clone()
    };
    let seed = |epoch, tag, text: &str| {
        service
            .store
            .append_memory_for_epoch_and_timeline(
                &ns, "tenant", "player", "slot", epoch, tag, "note", text,
            )
            .unwrap();
    };
    seed(1, "archive", SEMANTIC);
    seed(1, "different-room", OTHER_SCOPE);
    for i in 0..40 {
        seed(2, "", &format!("封印线索 {i:02}"));
    }

    let wire = std::thread::spawn(move || {
        let (stream, data) = accept_json(&remote, "/v2/embed");
        assert_eq!(data["texts"], json!([QUERY]));
        respond(stream, json!({"embeddings":{"float":[[1,0]]}}));
        let (stream, data) = accept_json(&remote, "/v2/embed");
        let texts = data["texts"].as_array().unwrap();
        assert_eq!(texts.len(), 41);
        assert!(!data.to_string().contains(OTHER_SCOPE));
        respond(
            stream,
            json!({"embeddings":{"float":texts.iter().map(|doc| {
                if doc.as_str().unwrap().contains(SEMANTIC) { [1, 0] } else { [0, 1] }
            }).collect::<Vec<_>>()}}),
        );
        let (stream, data) = accept_json(&remote, "/v2/rerank");
        let docs = data["documents"].as_array().unwrap();
        let promoted = docs.iter().position(|doc| doc == RERANKED).unwrap();
        let results = std::iter::once(promoted)
            .chain((0..docs.len()).filter(|&i| i != promoted))
            .map(|index| json!({"index":index, "relevance_score":0.9}))
            .collect::<Vec<_>>();
        respond(stream, json!({"results":results}));
        remote
    });

    let mut before = context(7, 0);
    before["allowed_timeline_tags"] = json!(["archive"]);
    let baseline = service.compose_epoch_memories(
        &session,
        &ns,
        2,
        &before,
        &[],
        &HashSet::new(),
        Some(QUERY),
    );
    assert!(!baseline
        .iter()
        .any(|r| r.contains(SEMANTIC) || r.contains(RERANKED)));
    let downlink = service.relay.subscribe_downlink("hub");
    let worker = Arc::clone(&service);
    let goal = std::thread::spawn(move || {
        worker.invoke_session(
            "fixture",
            json!({
                "context":before, "command":QUERY, "auto_submit":true, "max_rounds":2
            }),
        )
    });
    let (stream, prompt, round1) = accept_request(&planner);
    assert!(prompt.contains("MODE = OPENING"));
    let mut current = context(8, 1);
    current["allowed_timeline_tags"] = if revoke_archive {
        json!([])
    } else {
        json!(["archive"])
    };
    if early_handoff {
        // The archive scope can change while the initial planner is still
        // working. A speculative round must not send the old prompt again.
        current.as_object_mut().unwrap().remove("extensions_data");
        push_context(&service, "during-initial-plan", current);
        finish_plan(
            stream,
            r#"{"steps":[],"handoff":"deliberate","goal_status":"continue"}"#,
        );
    } else {
        finish_plan(
            stream,
            r##"{"steps":[["#01","companion",{}]],"goal_status":"completed"}"##,
        );
        reply_to(
            &service,
            &downlink,
            "queue.submit",
            json!({
                "queue_state":"completed",
                "step_receipts":[{"step_index":0, "method_id":"#01", "actor":"companion",
                    "state":"succeeded", "effect_summary":{"moved":false}}],
                "latest_context":current,
            }),
        );
        reply_to(&service, &downlink, "context.pull", current);
    }
    let (stream, prompt, round2) = accept_request(&planner);
    if !early_handoff {
        assert!(prompt.contains("MODE = VERIFY"));
    }
    assert_eq!(round2["state_brief"]["phase"], 1);
    finish_plan(stream, r#"{"steps":[],"goal_status":"completed"}"#);
    let result = goal.join().unwrap().unwrap();
    assert_eq!(result["rounds_executed"], 2);
    assert_eq!(result["goal_status"], "completed");
    let remote = wire.join().unwrap();
    assert!(matches!(remote.accept(), Err(e) if e.kind() == io::ErrorKind::WouldBlock));
    assert!(!prompt_contains(&round1, OTHER_SCOPE) && !prompt_contains(&round2, OTHER_SCOPE));
    [
        prompt_contains(&round1, SEMANTIC),
        prompt_contains(&round1, RERANKED),
        prompt_contains(&round2, SEMANTIC),
        prompt_contains(&round2, RERANKED),
    ]
}

#[test]
fn memory_goal_recall_keeps_remote_evidence_across_verified_rounds() {
    let allowed = two_round_goal(false, false);
    let revoked = two_round_goal(true, false);
    eprintln!("GOAL_RECALL allowed={allowed:?} revoked={revoked:?}");
    assert_eq!(allowed, [true; 4]);
    assert_eq!(revoked, [true, true, false, true]);
}

#[test]
fn memory_goal_recall_rechecks_scope_before_the_opening_handoff() {
    let allowed = two_round_goal(false, true);
    let revoked = two_round_goal(true, true);
    eprintln!("GOAL_HANDOFF_RECALL allowed={allowed:?} revoked={revoked:?}");
    assert_eq!(allowed, [true; 4]);
    assert_eq!(revoked, [true, true, false, true]);
}
