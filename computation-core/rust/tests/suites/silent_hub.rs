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
fn silent_connected_hub_returns_control_and_resumes_without_replay() {
    let dir = db_path().with_extension("silent-hub");
    fs::create_dir(&dir).unwrap();
    let db = dir.join("isolated.sqlite");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let phase = Arc::new(AtomicUsize::new(0));
    let p = phase.clone();
    let worker = thread::spawn(move || {
        let mut held = Vec::new();
        let (mut grants, mut chats, mut closes) = (0, 0, 0);
        serve_with_socket(
            listener,
            |op, v| match op {
                "session.authorize" => grants += 1,
                "chat.send" => chats += 1,
                "session.close" => closes += 1,
                "session.heartbeat" => (),
                "context.pull" => {
                    let lost = p.load(SeqCst) == 2;
                    v["rev"] = json!(if lost { 2 } else { 1 });
                    v["state_brief"]["trial"] = json!({"turn":u8::from(lost),"status":if lost {"lost"} else {"playing"},
                    "legal":if lost {json!([])} else {json!(["观察","等待"])}});
                }
                _ => panic!("unexpected operation"),
            },
            |op, s| {
                let phase = p.load(SeqCst);
                if phase != 1 && !(phase == 3 && op == "context.pull") {
                    return false;
                }
                assert!(matches!(
                    op,
                    "session.heartbeat" | "context.pull" | "session.close"
                ));
                // Keep the accepted stream open, without processing or writing a reply.
                held.push((op.to_owned(), s.try_clone().unwrap()));
                true
            },
        );
        (
            grants,
            chats,
            closes,
            held.into_iter().map(|(op, _)| op).collect::<Vec<_>>(),
        )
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
    assert_eq!(call("observe")["result"]["chat_delivered"], true);
    phase.store(1, SeqCst);
    let timed = |op| {
        let started = Instant::now();
        let response = d.call_with_timeout(json!({"op":op}), Duration::from_secs(45));
        let ms = started.elapsed().as_millis() as u64;
        if ms >= 18_000 {
            let path = dir.join("over-budget.json");
            fs::write(
                &path,
                json!({"op":op,"elapsed_ms":ms,"budget_ms":18000,"error":response["error"]})
                    .to_string(),
            )
            .unwrap();
            panic!("{}: {op} took {ms} ms", path.display());
        }
        (response, ms)
    };
    let (ask, a) = timed("ask_next");
    assert_eq!(ask["error"], "outcome_unknown");
    let (health, h) = timed("health");
    assert_eq!(health["result"]["lifecycle"], "fault");
    assert_eq!(health["result"]["session"], "unverified");
    assert_eq!(health["result"]["authorized"], false);
    let (stop, s) = timed("stop");
    assert_eq!(stop["error"], "outcome_unknown");
    phase.store(3, SeqCst);
    let (pull, pull_ms) = timed("ask_next");
    assert_eq!(pull["error"], "outcome_unknown");
    assert!(d.0.try_wait().unwrap().is_none());
    phase.store(2, SeqCst);
    let recovered = d.call(json!({"op":"observe"}));
    assert_eq!(recovered["result"]["rev"], 2);
    assert_eq!(recovered["result"]["status"], "Lost");
    assert_eq!(recovered["result"]["chat_delivered"], false);
    assert!(recovered["result"]["companion"].is_null());
    assert_eq!(
        d.call(json!({"op":"health"}))["result"]["lifecycle"],
        "active"
    );
    let start = Instant::now();
    assert_eq!(d.call(json!({"op":"stop"}))["ok"], true);
    let exit = d.0.wait().unwrap().code();
    let exit_ms = start.elapsed().as_millis() as u64;
    drop(TcpStream::connect(addr).unwrap());
    let (grants, chats, closes, held) = worker.join().unwrap();
    assert_eq!(
        (grants, chats, closes, exit, db.exists()),
        (1, 1, 1, Some(0), false)
    );
    assert_eq!(held.iter().filter(|op| *op == "session.close").count(), 1);
    let path = dir.join("receipt.json");
    fs::write(&path,serde_json::to_vec_pretty(&json!({"transport":"authenticated loopback; accepted sockets held without reply","held_operations":held,
        "ask_ms":a,"ask_pull_only_stall_ms":pull_ms,"health_ms":h,"stop_unknown_ms":s,"control_budget_ms":18000,"health":"fault/unverified","recovered_rev":2,"recovered_status":"Lost",
        "authorizations":grants,"chat_initial":1,"chat_total":chats,"queue_submits":0,"memory_db_created":false,"explicit_recovered_closes":closes,"stop_to_exit_ms":exit_ms,"daemon_exit":exit})).unwrap()).unwrap();
    println!("receipt={}", path.display());
}
