//! Real companion processes and SQLite; a synthetic loopback Hub, not a game trial.
use super::fixture::{db_path, wire};
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::Path,
    process::{Child, Command, Stdio},
    thread,
};

struct Daemon(Child, SocketAddr);
#[cfg(windows)]
#[path = "packaged_service.rs"]
mod packaged_service;
#[path = "silent_hub.rs"]
mod silent_hub;
#[path = "transport_gap.rs"]
mod transport_gap;
impl Daemon {
    fn start(hub: SocketAddr, path: &Path) -> Self {
        Self::launch(
            Command::new(env!("CARGO_BIN_EXE_mot-companiond")),
            hub,
            path,
        )
    }
    fn launch(mut cmd: Command, hub: SocketAddr, path: &Path) -> Self {
        let mut child = cmd
            .env(
                "MOT_COMPANION_TOKEN",
                "local-test-control-key-32-characters",
            )
            .env("MOT_CORE_TOKEN", "synthetic-credential")
            .env("MOT_CORE_ADDR", hub.to_string())
            .env("MOT_LISTEN", "127.0.0.1:0")
            .env("MOT_SLOT", "trial")
            .env("MOT_MEMORY_DB", path)
            .env_remove("MOT_RANKER_ADDR")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut ready = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut ready)
            .unwrap();
        Self(
            child,
            ready
                .trim()
                .strip_prefix("READY ")
                .unwrap()
                .parse()
                .unwrap(),
        )
    }
    fn call(&self, v: Value) -> Value {
        self.call_with_timeout(v, std::time::Duration::from_secs(5))
    }
    fn call_with_timeout(&self, mut v: Value, timeout: std::time::Duration) -> Value {
        if v.get("token").is_none() {
            v["token"] = json!("local-test-control-key-32-characters")
        }
        let mut s = TcpStream::connect(self.1).unwrap();
        s.set_read_timeout(Some(timeout)).unwrap();
        writeln!(s, "{v}").unwrap();
        let mut raw = String::new();
        BufReader::new(s).read_line(&mut raw).unwrap();
        serde_json::from_str(&raw).unwrap()
    }
}
impl Drop for Daemon {
    fn drop(&mut self) {
        if self.0.try_wait().unwrap().is_none() {
            self.0.kill().unwrap();
            self.0.wait().unwrap();
        }
    }
}
fn server(l: TcpListener) {
    serve(l, |_, _| {});
}
// Optional public-view override and wire counters for scripted event order.
fn serve(l: TcpListener, inspect: impl FnMut(&str, &mut Value)) {
    serve_with_cut(l, inspect, |_| false);
}
fn serve_with_cut(
    l: TcpListener,
    inspect: impl FnMut(&str, &mut Value),
    cut: impl Fn(&str) -> bool,
) {
    serve_with_socket(l, inspect, |op, _| cut(op));
}
fn serve_with_socket(
    l: TcpListener,
    mut inspect: impl FnMut(&str, &mut Value),
    mut intercept: impl FnMut(&str, &TcpStream) -> bool,
) {
    let (mut auth, mut view) = wire();
    let mut round = 0;
    let mut first_round_seen = false;
    for s in l.incoming() {
        let mut s = s.unwrap();
        let mut r = BufReader::new(&s);
        let mut header = String::new();
        let mut n = 0;
        let mut bearer = false;
        if r.read_line(&mut header).unwrap() == 0 {
            break;
        }
        assert!(header.starts_with("POST /g2a/v1/core "));
        loop {
            header.clear();
            r.read_line(&mut header).unwrap();
            if header == "\r\n" {
                break;
            }
            if let Some((k, v)) = header.split_once(':') {
                if k.eq_ignore_ascii_case("content-length") {
                    n = v.trim().parse().unwrap()
                }
                if k.eq_ignore_ascii_case("authorization") {
                    bearer = v.trim() == "Bearer synthetic-credential"
                }
            }
        }
        assert!(bearer);
        let mut body = vec![0; n];
        r.read_exact(&mut body).unwrap();
        let env: Value = serde_json::from_slice(&body).unwrap();
        if intercept(env["operation"].as_str().unwrap(), &s) {
            continue;
        }
        let sid = if env["operation"] == "session.authorize" {
            round += 1;
            format!("s{round}")
        } else {
            format!("s{round}")
        };
        let result = match env["operation"].as_str().unwrap() {
            "session.authorize" => {
                auth["session_id"] = json!(sid);
                auth["frozen_scope"]["player_id"] = json!(if matches!(round, 3 | 7) {
                    "other-player"
                } else {
                    "private-player"
                });
                auth["frozen_scope"]["game_instance_id"] = json!(if round == 4 {
                    "other-game"
                } else {
                    "private-game"
                });
                super::fixture::seal(&mut auth);
                auth.clone()
            }
            "context.pull" => {
                view["epoch"] = json!(round);
                // A celebration is for a witnessed transition, not for
                // attaching to an already finished board.
                let won = round == 1 && first_round_seen;
                view["rev"] = json!(if won { 2 } else { 1 });
                view["state_brief"]["trial"]["turn"] = json!(u8::from(won));
                view["state_brief"]["trial"]["status"] = json!(if won { "won" } else { "playing" });
                first_round_seen |= round == 1;
                view.clone()
            }
            "chat.send" => {
                assert!(!env["payload"].to_string().contains("PRIVATE"));
                json!({"delivered":true})
            }
            "session.heartbeat" => super::fixture::active(&auth),
            "session.close" => json!({}),
            _ => panic!("unexpected wire operation"),
        };
        if env["operation"] != "session.authorize" {
            assert_eq!(env["session_id"], sid);
        }
        let mut result = result;
        inspect(env["operation"].as_str().unwrap(), &mut result);
        let reply=json!({"request_id":env["request_id"],"g2a_version":"0.0.1","session_id":sid,"acceptance":"accepted","result":result}).to_string();
        write!(s,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",reply.len(),reply).unwrap();
    }
}
#[test]
fn new_epoch_seen_by_player_query_retires_delayed_win() {
    use std::sync::{Arc, Mutex};
    let path = db_path();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let state = Arc::new(Mutex::new((1u64, false, 0usize)));
    let shared = state.clone();
    let worker = thread::spawn(move || {
        serve(listener, |op, v| {
            let mut state = shared.lock().unwrap();
            match op {
                "context.pull" => {
                    v["epoch"] = json!(state.0);
                    v["rev"] = json!(if state.1 { 9 } else { 1 });
                    let t = &mut v["state_brief"]["trial"];
                    t["turn"] = json!(u8::from(state.1));
                    t["status"] = json!(if state.1 { "won" } else { "playing" });
                    t["legal"] = if state.1 {
                        json!([])
                    } else {
                        json!([format!("观察{}", state.0)])
                    };
                }
                "chat.send" => state.2 += 1,
                _ => {}
            }
        })
    });
    let mut d = Daemon::start(addr, &path);
    let call = |op| d.call(json!({"op":op}));
    assert_eq!(call("open")["ok"], true);
    assert_eq!(
        d.call(json!({"op":"presence","value":"timely"}))["ok"],
        true
    );
    assert_eq!(call("observe")["result"]["chat_delivered"], true);
    state.lock().unwrap().0 = 2;
    assert_eq!(call("ask_next")["result"]["choice"], "观察2");
    {
        let mut state = state.lock().unwrap();
        state.0 = 1;
        state.1 = true;
    }
    let late = call("observe");
    assert_eq!(
        late["error"],
        "stale_context",
        "late={late}; chat sends={}",
        state.lock().unwrap().2
    );
    assert_eq!(call("ask_next")["error"], "stale_context");
    assert_eq!(state.lock().unwrap().2, 1);
    {
        let mut state = state.lock().unwrap();
        state.0 = 2;
        state.1 = false;
    }
    let current = call("observe");
    assert_eq!(current["result"]["suggestion"]["choice"], "观察2");
    assert_eq!(
        current["result"]["companion"]["reason"],
        "first_public_view"
    );
    // This time the new epoch has already produced a player-facing hint and
    // a live suggestion ticket, not just a read-only answer.
    let ticket = current["result"]["suggestion"]["ticket"].as_str().unwrap();
    let before = call("ask_next");
    assert_eq!(before["result"]["choice"], "观察2");
    let chats_before = state.lock().unwrap().2;
    {
        let mut state = state.lock().unwrap();
        state.0 = 1;
        state.1 = true;
    }
    let mut rejected = 0;
    for op in ["observe", "ask_next", "observe"] {
        assert_eq!(call(op)["error"], "stale_context");
        rejected += 1;
    }
    {
        let mut state = state.lock().unwrap();
        assert_eq!(state.2, chats_before);
        state.0 = 2;
        state.1 = false;
    }
    assert_eq!(call("ask_next"), before);
    let repeated = call("observe");
    let view = &repeated["result"];
    assert_eq!(view["epoch"], 2);
    assert_eq!(view["rev"], current["result"]["rev"]);
    assert_eq!(view["delta"], "unchanged");
    assert_eq!(view["suggestion"]["ticket"], ticket);
    assert_eq!(view["suggestion"], current["result"]["suggestion"]);
    assert!(view["companion"].is_null());
    assert_eq!(view["chat_delivered"], false);
    assert_eq!(state.lock().unwrap().2, 2);
    assert_eq!(call("stop")["ok"], true);
    let exit = d.0.wait().unwrap().code();
    assert_eq!(exit, Some(0));
    drop(d);
    drop(TcpStream::connect(addr).unwrap());
    worker.join().unwrap();
    assert!(!path.exists());
    let evidence = path.with_extension("epoch-after-hint.json");
    std::fs::write(
        &evidence,
        serde_json::to_vec_pretty(&json!({
            "transport":"synthetic loopback Hub; real mot-companiond",
            "epoch":view["epoch"], "rev":view["rev"], "late_epoch":1, "late_rev":9,
            "post_hint_stale_rejections":rejected, "repeated_delta":view["delta"],
            "same_ticket_and_suggestion":true, "same_ask_answer":true,
            "chats_before_late":chats_before,"chats_after_replay":state.lock().unwrap().2,
            "queue_submits":0,"memory_db_created":path.exists(),"daemon_exit":exit
        }))
        .unwrap(),
    )
    .unwrap();
    println!("epoch_after_hint_receipt={}", evidence.display());
}
#[test]
fn two_games_restart_edit_isolate_delete_no_resurrection() {
    let path = db_path();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let worker = thread::spawn(move || server(l));
    for i in 1..=7 {
        let d = Daemon::start(addr, &path);
        assert_eq!(
            d.call(json!({"op":"open","token":"wrong"}))["error"],
            "unauthenticated"
        );
        assert_eq!(d.call(json!({"op":"open"}))["ok"], true);
        let facts = d.call(json!({"op":"memory"}))["result"].clone();
        if matches!(i, 1 | 2 | 5 | 6) {
            assert_eq!(
                d.call(json!({"op":"presence","value":"timely"}))["ok"],
                true
            );
        }
        let v = d.call(json!({"op":"observe"}));
        assert!(v["ok"] == true && !v.to_string().contains("PRIVATE"));
        match i {
            1 => {
                assert_eq!(v["result"]["status"], "Playing");
                let v = d.call(json!({"op":"observe"}));
                assert_eq!(v["result"]["status"], "Won");
                assert_eq!(v["result"]["companion"]["reason"], "public_win");
                assert_eq!(
                    d.call(json!({"op":"remember","key":"style","value":"warm"}))["error"],
                    "consent_required"
                );
                assert_eq!(d.call(json!({"op":"remember","key":"style","value":"PRIVATE-RAW-CHAT","consent":true}))["error"],"invalid_fact");
                assert!(!path.exists());
                for (k, val) in [("style", "quiet"), ("milestone", "shared_win")] {
                    assert_eq!(
                        d.call(json!({"op":"remember","key":k,"value":val,"consent":true}))["ok"],
                        true
                    );
                }
            }
            2 => {
                assert_eq!(facts, json!({"style":"quiet","milestone":"shared_win"}));
                assert!(v["result"]["companion"].is_null());
                assert_eq!(
                    d.call(json!({"op":"remember","key":"style","value":"warm","consent":true}))
                        ["ok"],
                    true
                );
            }
            3 | 4 => {
                assert_eq!(facts, json!({"style":null,"milestone":null}));
                assert_eq!(v["result"]["chat_delivered"], false);
                if i == 3 {
                    // B uses the same game, slot, DB and key as A; only the
                    // authorized player differs. Give B a value worth preserving.
                    assert_eq!(
                        d.call(
                            json!({"op":"remember","key":"style","value":"quiet","consent":true})
                        )["result"]["saved"],
                        true
                    );
                    assert_eq!(
                        d.call(json!({"op":"memory"}))["result"],
                        json!({"style":"quiet","milestone":null})
                    );
                }
            }
            5 => {
                assert_eq!(facts["style"], "warm");
                // A directly saved win has no reviewed public scene.
                assert!(!v["result"]["companion"]["text"]
                    .as_str()
                    .unwrap()
                    .starts_with("上次"));
                assert_eq!(
                    d.call(json!({"op":"forget","key":"style"}))["result"]["deleted"],
                    true
                );
                assert_eq!(
                    d.call(json!({"op":"memory"}))["result"],
                    json!({"style":null,"milestone":"shared_win"})
                );
                assert_eq!(d.call(json!({"op":"forget","key":"milestone"}))["ok"], true);
            }
            6 => {
                assert_eq!(facts, json!({"style":null,"milestone":null}));
                assert!(!v["result"]["companion"]["text"]
                    .as_str()
                    .unwrap()
                    .starts_with("上次"))
            }
            7 => {
                // Fresh B process/grant after A's deletion and A's restart.
                assert_eq!(facts, json!({"style":"quiet","milestone":null}));
                assert_eq!(v["result"]["chat_delivered"], false);
            }
            _ => unreachable!(),
        }
        assert_eq!(d.call(json!({"op":"close"}))["ok"], true);
    }
    drop(TcpStream::connect(addr).unwrap());
    worker.join().unwrap();
    let bytes = std::fs::read(path).unwrap();
    let contents = String::from_utf8_lossy(&bytes);
    for forbidden in [
        "PRIVATE",
        "private-player",
        "private-game",
        "synthetic-credential",
        "local-test-control",
        "shared_win",
    ] {
        assert!(!contents.contains(forbidden));
    }
}
