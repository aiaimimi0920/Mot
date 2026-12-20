use super::super::reaction_tests::{accept_request, context, finish_plan, fixture};
use super::*;
use std::{net::TcpListener, thread, time::Duration};

const ID: &str = "0123456789abcdef0123456789abcdef";

#[test]
fn in_flight_repeat_does_not_interrupt_the_goal_and_replay_never_calls_the_model() {
    let model = TcpListener::bind("127.0.0.1:0").unwrap();
    model.set_nonblocking(true).unwrap();
    let (svc, session) = fixture(&model);
    session.lock().unwrap().auto_submit = false;
    let down = svc.relay.subscribe_downlink("hub");
    let body = json!({"request_id":ID,"command":"看看"}).to_string();
    let query = json!({"request_id":ID,"command_digest":domain_sha256_hex("mot.command.v1","看看".as_bytes())}).to_string();
    let call = |text: &str, lookup| svc.command_response("fixture", text.as_bytes(), lookup);
    assert_eq!(call(&query, true).0, 404);
    assert_eq!(call(&body, true).0, 400);
    assert_eq!(call(&query, false).0, 400);
    assert_eq!(call(&body.replace(ID, "X"), false).0, 400);
    assert_eq!(call(&body.replace("看看", "  "), false).0, 400);
    assert_eq!(session.lock().unwrap().goal_generation, 0);

    let worker = Arc::clone(&svc);
    let first = body.clone();
    let goal = thread::spawn(move || worker.command_response("fixture", first.as_bytes(), false));
    let frame: Value =
        serde_json::from_str(&down.recv_timeout(Duration::from_secs(3)).unwrap()).unwrap();
    assert_eq!(frame["body"]["operation"], "context.pull");
    svc.relay.handle_uplink("hub", json!({
        "kind":"reply","tunnel_req_id":frame["tunnel_req_id"],
        "reply":{"request_id":frame["body"]["request_id"],"g2a_version":g2a_origin::G2A_WIRE_VERSION,
            "acceptance":"accepted","result":context(7, 0)}
    })).unwrap();
    let (stream, _, data) = accept_request(&model);
    assert_eq!(data["player_command"], "看看");
    assert_eq!(call(&body, false), error(409, "command_pending"));
    assert_eq!(call(&query, true), error(409, "command_pending"));
    let other = body.replace("看看", "打开");
    assert_eq!(call(&other, false), error(409, "command_conflict"));
    finish_plan(
        stream,
        r#"{"steps":[],"reply_text":"已查看","goal_status":"completed"}"#,
    );
    let (status, receipt) = goal.join().unwrap();
    assert_eq!(status, 200, "{receipt}");
    assert_eq!(receipt["replayed"], false);
    assert_eq!(receipt["result"]["activity_seq"], 1);
    assert_eq!(call(&other, false), error(409, "command_conflict"));
    svc.set_session_state("fixture", "suspended").unwrap();
    for (raw, lookup) in [(&body, false), (&query, true)] {
        let (status, replay) = call(raw, lookup);
        assert_eq!(status, 200);
        assert_eq!(replay["result"], receipt["result"]);
        assert_eq!(replay["replayed"], true);
    }
    assert_eq!(session.lock().unwrap().state, "suspended");
    assert_eq!(session.lock().unwrap().activities.len(), 1);
    assert!(down.try_recv().is_err());
    assert!(model.accept().is_err());
    session.lock().unwrap().clear_epoch_memory();
    assert_eq!(
        call(&body, false),
        error(409, "command_receipt_unavailable")
    );
}

#[test]
fn eviction_failure_and_clear_during_flight_cannot_reopen_an_id() {
    let mut book = CommandReceipts::default();
    let start = |b: &mut CommandReceipts, id| b.begin(id, "hash", false, true);
    for id in 0..=MAX_RECEIPTS as u128 {
        assert_eq!(start(&mut book, id), Ok(None));
        book.finish(id, Some(Arc::from(b"{}".as_slice())));
    }
    assert_eq!(book.recent.len(), MAX_RECEIPTS);
    assert_eq!(start(&mut book, 0), Err("command_receipt_unavailable"));
    start(&mut book, 101).unwrap();
    book.finish(101, Some(Arc::from(vec![0; MAX_BYTES])));
    assert_eq!(book.recent.len(), 1);
    start(&mut book, 102).unwrap();
    book.finish(102, None);
    start(&mut book, 103).unwrap();
    book.forget_contents();
    book.finish(103, Some(Arc::from(b"{}".as_slice())));
    assert_eq!(book.bytes, 0);
    for id in [1, 101, 102, 103] {
        assert_eq!(start(&mut book, id), Err("command_receipt_unavailable"));
    }
    book.reserved.extend(0..MAX_IDS as u128);
    assert_eq!(start(&mut book, 9999), Err("command_capacity"));
}
