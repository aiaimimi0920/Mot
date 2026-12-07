use super::fixture::{db_path, Mock};
use g2a_companion_core::{agent::Agent, memory::Memory};
use serde_json::json;

#[test]
fn repair_before_refill_needs_current_evidence() {
    let h = Mock::default();
    let path = db_path();
    let mut a = Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None)
        .local_policy(false, false);
    let ask = json!({"op":"ask_next"});
    a.command(&json!({"op":"open"})).unwrap();
    let rule = "首拍刺孔后每拍流失两气；堵漏后可以重新充气，满五气方可起浮。";
    let sample = json!({"turn":2,"status":"playing","objective":rule,"remaining":4,
        "legal":["充气","堵孔"],"state":{"气":4,"孔":1,"起浮":0}});
    let set = |rev, t| {
        let mut d = h.0.borrow_mut();
        d.view["rev"] = json!(rev);
        d.view["state_brief"]["trial"] = t;
    };
    set(3, sample.clone());
    assert_eq!(a.command(&ask).unwrap()["choice"], "堵孔");
    a.command(&json!({"op":"observe"})).unwrap();
    for (key, value) in [
        ("state", json!({"气":4,"起浮":0})),
        ("state", json!({"气":4,"孔":0,"起浮":0})),
        ("legal", json!(["充气"])),
        ("objective", json!(rule.replace("五气", "四气"))),
        ("remaining", json!(2)),
    ] {
        let mut next = sample.clone();
        next[key] = value;
        set(4, next);
        assert!(a.command(&ask).unwrap()["choice"].is_null());
    }
    set(2, sample);
    assert_eq!(a.command(&ask), Err("stale_context"));
    assert!(h
        .0
        .borrow()
        .calls
        .iter()
        .all(|(op, _)| op != "queue.submit" && op != "chat.send"));
    assert!(!path.exists());
}

#[test]
fn next_step_tracks_public_stage_and_style_without_sending_or_minting_a_ticket() {
    let h = Mock::default();
    let path = db_path();
    let mut a = Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None);
    let ask = json!({"op":"ask_next"});
    a.command(&json!({"op":"open"})).unwrap();
    a.command(&json!({"op":"presence","value":"timely"}))
        .unwrap();
    for (turn, choice) in [(0, "校表"), (1, "登站")] {
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(turn + 1);
            let t = &mut d.view["state_brief"]["trial"];
            t["objective"] = json!("气压表可能有偏差，确定绳长");
            t["turn"] = json!(turn);
            t["state"] = json!({"站":0,"表":if turn==0 {-1}else{1},"_hidden":"PRIVATE"});
            t["legal"] = json!(["登站", "校表"]);
        }
        if turn == 1 {
            a.command(&json!({"op":"remember","key":"style","value":"quiet","consent":true}))
                .unwrap();
        }
        let count = h.0.borrow().calls.len();
        let answer = a.command(&ask).unwrap();
        assert_eq!(answer["choice"], choice);
        assert!(answer["why"].as_str().unwrap().contains(if turn == 0 {
            "偏差"
        } else {
            "表值是 1"
        }));
        assert_eq!(
            answer["reply"],
            if turn == 0 {
                "我陪你看着，走哪一步由你定。"
            } else {
                "你来选。"
            }
        );
        assert!(answer.get("ticket").is_none() && !answer.to_string().contains("PRIVATE"));
        assert_eq!(a.command(&ask).unwrap(), answer);
        assert!(h.0.borrow().calls[count..]
            .iter()
            .all(|(op, _)| matches!(op.as_str(), "session.heartbeat" | "context.pull")));
        if turn == 0 {
            assert!(!path.exists());
            assert_eq!(
                a.command(&json!({"op":"confirm","ticket":"unused"}))
                    .unwrap_err(),
                "no_suggestion"
            );
        }
        let observed = a.command(&json!({"op":"observe"})).unwrap();
        assert_eq!(observed["suggestion"]["explanation"], answer["why"]);
        if turn == 0 {
            assert_eq!(observed["chat_delivered"], true);
        }
    }
    a.command(&json!({"op":"mute_round"})).unwrap();
    let muted = a.command(&ask).unwrap();
    assert_eq!(muted["choice"], "登站");
    assert!(muted["reply"].is_null());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn no_legal_next_step_and_no_cached_reply_after_close() {
    let h = Mock::default();
    let path = db_path();
    let mut a = Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None)
        .local_policy(false, false);
    let ask = json!({"op":"ask_next"});
    a.command(&json!({"op":"open"})).unwrap();
    assert!(a.command(&ask).unwrap()["choice"].is_string());
    h.0.borrow_mut().view["state_brief"]["trial"]["legal"] = json!([]);
    let none = a.command(&ask).unwrap();
    assert!(none["choice"].is_null() && none["why"].as_str().unwrap().contains("没有"));
    a.command(&json!({"op":"close"})).unwrap();
    let calls = h.0.borrow().calls.len();
    assert_eq!(a.command(&ask).unwrap_err(), "not_connected");
    assert_eq!(h.0.borrow().calls.len(), calls);
    assert!(!path.exists());
}
