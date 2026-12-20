use super::fixture::{db_path, seal, Mock};
use g2a_companion_core::{agent::Agent, memory::Memory};
use serde_json::{json, Value};

// Synthetic author's public pickup kiosk. Advance the clock, never the action queue.
fn kiosk(turn: u64, opens: u64) -> Value {
    let count = opens - turn;
    json!({"status":"playing","turn":turn,"remaining":3,
        "state":{"取片倒计时":count},
        "legal":if count == 0 {vec!["等待","取片"]} else {vec!["等待"]},
        "mot_public_timing":{"kind":"pickup_window_v1","choice":"取片",
            "for_turn":turn,"opens_at_turn":opens}})
}

fn snapshot(h: &Mock, epoch: u64, rev: u64, trial: Value) {
    let mut d = h.0.borrow_mut();
    d.view["epoch"] = json!(epoch);
    d.view["rev"] = json!(rev);
    d.view["state_brief"]["trial"] = trial;
}

fn read_only(run: impl FnOnce(&Mock, &mut Agent<Mock>)) {
    let h = Mock::default();
    {
        let mut d = h.0.borrow_mut();
        d.auth["frozen_scope"]["allow_chat"] = json!(false);
        d.auth["frozen_scope"]["permitted_methods"] = json!({});
        seal(&mut d.auth);
        d.view["active_methods"] = json!([]);
    }
    let path = db_path();
    let mut a =
        Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None).local_policy(true, false);
    assert_eq!(a.command(&json!({"op":"observe"})), Err("not_connected"));
    a.command(&json!({"op":"open"})).unwrap();
    run(&h, &mut a);
    assert!(!path.exists());
    assert!(h.0.borrow().calls.iter().all(|(op, _)| matches!(
        op.as_str(),
        "session.authorize" | "context.pull" | "session.heartbeat"
    )));
}

#[test]
fn public_timing_from_wait_to_available_and_revocation() {
    read_only(|h, a| {
        for (turn, expected) in [(4, "尚未开放"), (5, "按钮现在亮着")] {
            snapshot(h, 1, turn, kiosk(turn, 5));
            let out = a.command(&json!({"op":"observe"})).unwrap();
            assert!(out["local_note"].as_str().unwrap().contains(expected));
            assert!(out["suggestion"].is_null() && out["companion"].is_null());
            assert_eq!(out["chat_delivered"], false);
            assert!(out.get("ticket").is_none());
        }
        h.0.borrow_mut().mode = "revoked";
        assert_eq!(a.command(&json!({"op":"observe"})), Err("revoked"));
        assert_eq!(a.command(&json!({"op":"observe"})), Err("not_connected"));
    });
}

#[test]
fn public_timing_legacy_withdrawal_replay_and_epoch_boundary() {
    read_only(|h, a| {
        let op = json!({"op":"observe"});
        let p = kiosk(4, 5);
        snapshot(h, 1, 2, p.clone());
        assert!(a.command(&op).unwrap().get("local_note").is_some());
        let mut legacy = p.clone();
        legacy.as_object_mut().unwrap().remove("mot_public_timing");
        snapshot(h, 1, 3, legacy);
        assert_eq!(
            a.command(&op).unwrap(),
            json!({"mode":"read_only","epoch":1,"rev":3,
            "turn":4,"status":"Playing","suggestion":null,"companion":null,"chat_delivered":false})
        );
        snapshot(h, 1, 2, p.clone());
        assert_eq!(a.command(&op), Err("stale_context"));
        for rev in [3, 3] {
            snapshot(h, 1, rev, p.clone());
            assert!(a.command(&op).unwrap().get("local_note").is_none());
        }
        snapshot(h, 2, 1, kiosk(0, 0));
        assert!(a.command(&op).unwrap()["local_note"]
            .as_str()
            .unwrap()
            .contains("归零"));
        snapshot(h, 1, 4, p);
        assert_eq!(a.command(&op), Err("stale_context"));
    });
}

#[test]
fn public_timing_ignores_unknown_stale_and_contradictory_panels() {
    read_only(|h, a| {
        for (i, (path, value)) in [
            ("/mot_public_timing/kind", json!("other")),
            ("/mot_public_timing/for_turn", json!(3)),
            ("/state/取片倒计时", json!(0)),
            ("/legal", json!(["取片"])),
            ("/remaining", json!(1)),
            ("/status", json!("won")),
        ]
        .into_iter()
        .enumerate()
        {
            let mut p = kiosk(4, 5);
            *p.pointer_mut(path).unwrap() = value;
            snapshot(h, 1, 1 + i as u64, p);
            assert!(
                a.command(&json!({"op":"observe"}))
                    .unwrap()
                    .get("local_note")
                    .is_none(),
                "{path}"
            );
        }
        let mut extra = kiosk(4, 5);
        extra["mot_public_timing"]["text"] = json!("NOT_FOR_OUTPUT");
        snapshot(h, 1, 8, extra);
        let out = a.command(&json!({"op":"observe"})).unwrap();
        assert!(out.get("local_note").is_none() && !out.to_string().contains("NOT_FOR_OUTPUT"));
    });
}
