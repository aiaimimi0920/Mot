use super::fixture::{db_path, Mock};
use g2a_companion_core::{agent::Agent, memory::Memory, mood::CompanionModel};
use serde_json::json;
struct BadModel;
#[test]
fn recall_is_reviewed_scene_bound_and_never_sent_by_the_agent() {
    let h = Mock::default();
    let path = db_path();
    let new = || Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None);
    let set = |epoch, scene, status| {
        let mut d = h.0.borrow_mut();
        d.view["epoch"] = json!(epoch);
        d.view["rev"] = json!(if status == "lost" { 2 } else { 1 });
        let t = &mut d.view["state_brief"]["trial"];
        t["status"] = json!(status);
        t["id"] = json!(scene);
    };
    let ask = json!({"op":"ask_retry"});
    let mut a = new();
    a.command(&json!({"op":"open"})).unwrap();
    set(1, "01-01", "playing");
    a.command(&json!({"op":"observe"})).unwrap();
    set(1, "01-01", "lost");
    a.command(&json!({"op":"observe"})).unwrap();
    let card = a.command(&json!({"op":"review_learning"})).unwrap()["proposal"].clone();
    assert_eq!(card["public_trial"], "01-01");
    assert!(!path.exists());
    let vote = json!({"op":"decide_learning","ticket":card["ticket"],"approved":true});
    set(1, "01-02", "lost");
    assert_eq!(a.command(&vote).unwrap_err(), "invalid_review");
    set(1, "01-01", "lost");
    a.command(&vote).unwrap();
    drop(a);
    let mut a = new();
    a.command(&json!({"op":"open"})).unwrap();
    let calls = h.0.borrow().calls.len();
    for (epoch, scene, hit) in [
        (1, "01-01", false),
        (2, "01-02", false),
        (2, "PRIVATE", false),
        (2, "01-01", true),
    ] {
        set(epoch, scene, "playing");
        let r = a.command(&ask).unwrap();
        assert_eq!(r["reply"].is_string(), hit);
        assert!(!r.to_string().contains("PRIVATE"));
    }
    assert!(h.0.borrow().calls[calls..]
        .iter()
        .all(|(op, _)| matches!(op.as_str(), "session.heartbeat" | "context.pull")));
    a.command(&json!({"op":"observe"})).unwrap();
    a.command(&json!({"op":"mute_round"})).unwrap();
    assert!(a.command(&ask).unwrap()["reply"].is_null());
    h.0.borrow_mut().mode = "revoked";
    assert_eq!(a.command(&ask).unwrap_err(), "revoked");
    std::fs::remove_file(path).unwrap();
}
#[test]
fn resident_idle_and_unsupported_health_do_not_acquire_authority() {
    for (slot, expected) in [("trial", "idle"), ("no-adapter", "unsupported")] {
        let h = Mock::default();
        let mut a = Agent::new(h.clone(), slot.into(), Memory(db_path()), None);
        if expected == "unsupported" {
            assert_eq!(
                a.command(&json!({"op":"open"})).unwrap_err(),
                "unsupported_game"
            );
        }
        a.tick().unwrap();
        let health = a.command(&json!({"op":"health"})).unwrap();
        assert_eq!(health["lifecycle"], expected);
        assert_eq!(health["last_tick"], "idle");
        assert!(h.0.borrow().calls.is_empty());
    }
}
#[test]
fn resident_tick_recovers_only_an_existing_grant_and_never_plays() {
    let h = Mock::default();
    let path = db_path();
    let mut a = Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None);
    a.command(&json!({"op":"open"})).unwrap();
    a.command(&json!({"op":"presence","value":"timely"}))
        .unwrap();
    a.tick().unwrap();
    h.0.borrow_mut().mode = "offline";
    assert_eq!(a.tick(), Err("outcome_unknown"));
    h.0.borrow_mut().mode = "success";
    a.tick().unwrap(); // Same frame after a transient loss: no repeat welcome.
    h.0.borrow_mut().mode = "revoked";
    assert_eq!(a.tick(), Err("revoked"));
    h.0.borrow_mut().mode = "success";
    let n = h.0.borrow().calls.len();
    a.tick().unwrap();
    assert_eq!(h.0.borrow().calls.len(), n);
    let data = h.0.borrow();
    let count = |name: &str| data.calls.iter().filter(|(op, _)| op == name).count();
    assert_eq!(
        (
            count("session.authorize"),
            count("context.pull"),
            count("chat.send"),
            count("queue.submit")
        ),
        (1, 2, 1, 0)
    );
    assert!(!path.exists());
}
impl CompanionModel for BadModel {
    fn pick(&self, _: &str) -> Option<usize> {
        Some(usize::MAX)
    }
}

#[test]
fn pending_card_is_ephemeral_and_decision_single_use() {
    let h = Mock::default();
    let path = db_path();
    let new = || {
        Agent::new(
            h.clone(),
            "trial".into(),
            Memory(path.clone()),
            Some(Box::new(BadModel)),
        )
    };
    let mut a = new();
    a.command(&json!({"op":"open"})).unwrap();
    a.command(&json!({"op":"presence","value":"timely"}))
        .unwrap();
    let first = a.command(&json!({"op":"observe"})).unwrap();
    assert_eq!(first["delta"], "first_frame");
    assert_eq!(first["companion"]["reason"], "first_public_view");
    assert!(a.command(&json!({"op":"mute_round"})).unwrap()["muted"] == true);
    {
        let mut d = h.0.borrow_mut();
        d.view["rev"] = json!(2);
        d.view["state_brief"]["trial"]["status"] = json!("lost");
    }
    let loss = a.command(&json!({"op":"observe"})).unwrap();
    assert_eq!(loss["delta"], "status_changed");
    assert!(loss["companion"].is_null());
    let review = json!({"op":"review_learning"});
    let card = a.command(&review).unwrap()["proposal"].clone();
    assert_eq!(card["value"], "shared_retry");
    assert_eq!(
        a.command(&json!({"op":"observe"})).unwrap()["delta"],
        "unchanged"
    );
    assert_eq!(a.command(&review).unwrap()["proposal"], card);
    let approve = json!({"op":"decide_learning","ticket":card["ticket"],"approved":true});
    assert!(a
        .command(&json!({"op":"decide_learning","ticket":card["ticket"]}))
        .is_err());
    assert!(!path.exists());
    h.0.borrow_mut().mode = "offline";
    assert_eq!(
        a.command(&json!({"op":"health"})).unwrap()["session"],
        "unverified"
    );
    assert!(a.command(&approve).is_err());
    assert!(!path.exists());
    h.0.borrow_mut().mode = "revoked";
    assert_eq!(a.command(&review).unwrap_err(), "revoked");
    assert!(a.command(&approve).is_err());
    assert_eq!(
        a.command(&json!({"op":"health"})).unwrap()["session"],
        "needs_grant"
    );
    drop(a);
    h.0.borrow_mut().mode = "success";
    let mut b = new();
    b.command(&json!({"op":"open"})).unwrap();
    b.command(&json!({"op":"observe"})).unwrap();
    assert!(b.command(&review).unwrap()["proposal"].is_null());
    assert!(b.command(&approve).is_err());
    assert!(!path.exists());
    assert!(!h
        .0
        .borrow()
        .calls
        .iter()
        .any(|(op, _)| op == "queue.submit"));
}

#[test]
fn rejected_or_withdrawn_card_cannot_be_replayed() {
    let h = Mock::default();
    let path = db_path();
    let mut a = Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None);
    a.command(&json!({"op":"open"})).unwrap();
    for (epoch, accept) in [(1, false), (2, true)] {
        {
            let mut d = h.0.borrow_mut();
            d.view["epoch"] = json!(epoch);
            d.view["rev"] = json!(1);
            d.view["state_brief"]["trial"]["status"] = json!("playing");
        }
        a.command(&json!({"op":"observe"})).unwrap();
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(2);
            d.view["state_brief"]["trial"]["status"] = json!("won");
        }
        a.command(&json!({"op":"observe"})).unwrap();
        let card = a.command(&json!({"op":"review_learning"})).unwrap();
        let cmd =
            json!({"op":"decide_learning","ticket":card["proposal"]["ticket"],"approved":accept});
        assert_eq!(a.command(&cmd).unwrap()["saved"], accept);
        assert_eq!(path.exists(), accept);
        if accept {
            assert_eq!(
                a.command(&json!({"op":"memory"})).unwrap()["milestone"],
                "shared_win"
            );
            a.command(&json!({"op":"forget","key":"milestone"}))
                .unwrap();
        }
        assert!(a.command(&cmd).is_err());
        assert!(a.command(&json!({"op":"memory"})).unwrap()["milestone"].is_null());
    }
    std::fs::remove_file(path).unwrap();
}
