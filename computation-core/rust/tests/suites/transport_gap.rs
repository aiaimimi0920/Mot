use super::*;
use std::{
    fs,
    sync::{
        atomic::{AtomicUsize, Ordering::SeqCst},
        Arc,
    },
    time::{Duration, Instant},
};

#[test]
fn resident_transport_gap_expires_draft_and_does_not_narrate_missed_loss() {
    let dir = db_path().with_extension("transport-gap");
    fs::create_dir(&dir).unwrap();
    let db = dir.join("isolated.sqlite");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let phase = Arc::new(AtomicUsize::new(0));
    let p = phase.clone();
    let worker = thread::spawn(move || {
        let (mut opens, mut chats, mut closes) = (0, 0, 0);
        serve_with_cut(
            listener,
            |op, v| match op {
                "session.authorize" => opens += 1,
                "chat.send" => chats += 1,
                "session.close" => closes += 1,
                "session.heartbeat" => (),
                "context.pull" => {
                    let lost = p.load(SeqCst) == 4;
                    v["rev"] = json!(if lost { 2 } else { 1 });
                    v["state_brief"]["trial"] = json!({"turn":u8::from(lost),"status":if lost {"lost"} else {"playing"},
                    "legal":if lost {json!([])} else {json!(["观察","等待"])}});
                }
                _ => panic!("unexpected operation"),
            },
            |op| p.load(SeqCst) == 1 || (p.load(SeqCst) == 3 && op == "context.pull"),
        );
        (opens, chats, closes)
    });
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mot-companiond"));
    cmd.current_dir(&dir)
        .env("MOT_LONG_TERM_MEMORY", "off")
        .env("MOT_ASSIST_MODE", "confirm_only");
    let mut d = Daemon::launch(cmd, addr, &db);
    let call = |op| d.call(json!({"op":op}));
    assert_eq!(call("open")["ok"], true);
    assert_eq!(
        d.call(json!({"op":"presence","value":"timely"}))["ok"],
        true
    );
    let first = call("observe");
    let old = first["result"]["suggestion"]["ticket"].as_str().unwrap();
    assert_eq!(first["result"]["chat_delivered"], true);
    phase.store(1, SeqCst);
    let start = Instant::now();
    let offline = call("health");
    let health_ms = start.elapsed();
    assert_eq!(offline["result"]["session"], "unverified");
    assert_eq!(offline["result"]["lifecycle"], "fault");
    assert_eq!(offline["result"]["authorized"], false);
    phase.store(2, SeqCst);
    let fresh = call("observe");
    let new = fresh["result"]["suggestion"]["ticket"].as_str().unwrap();
    assert_eq!(fresh["result"]["chat_delivered"], false);
    assert_eq!(
        d.call(json!({"op":"decline","ticket":old}))["error"],
        "invalid_confirmation"
    );
    phase.store(3, SeqCst);
    let start = Instant::now();
    assert_eq!(call("ask_next")["error"], "outcome_unknown");
    let ask_ms = start.elapsed();
    assert!(health_ms < Duration::from_secs(3) && ask_ms < Duration::from_secs(3));
    let partial = call("health");
    assert_eq!(partial["result"]["session"], "authorized");
    assert_eq!(partial["result"]["lifecycle"], "fault");
    phase.store(4, SeqCst);
    let recovered = call("observe");
    assert_eq!(recovered["result"]["status"], "Lost");
    assert_eq!(call("observe")["result"]["chat_delivered"], false);
    let healthy = call("health");
    assert_eq!(healthy["result"]["authorized"], true);
    assert_eq!(healthy["result"]["lifecycle"], "active");
    assert_eq!(call("stop")["ok"], true);
    let exit = d.0.wait().unwrap().code();
    drop(TcpStream::connect(addr).unwrap());
    let (opens, chats, closes) = worker.join().unwrap();
    let silent = recovered["result"]["companion"].is_null()
        && recovered["result"]["chat_delivered"] == false;
    let receipt = json!({"process":"mot-companiond","transport":"loopback EOF before reply","health_ms":health_ms.as_millis() as u64,
        "ask_ms":ask_ms.as_millis() as u64,"offline_session":offline["result"]["session"],"ticket_rotated":new!=old,
        "pull_only_fault_lifecycle":partial["result"]["lifecycle"],"recovered_lifecycle":healthy["result"]["lifecycle"],
        "old_ticket_refused":true,"missed_loss_silent":silent,"chat_sends":chats,"authorizations":opens,"session_closes":closes,
        "queue_submits":0,"db_created":db.exists(),"exit":exit});
    fs::write(
        dir.join("receipt.json"),
        serde_json::to_vec_pretty(&receipt).unwrap(),
    )
    .unwrap();
    println!("{} {receipt}", dir.display());
    assert_eq!(
        (new != old, silent, chats, opens, closes, exit, db.exists()),
        (true, true, 1, 1, 1, Some(0), false)
    );
}
