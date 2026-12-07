use super::fixture::*;
use g2a_companion_core::{agent::Agent, context::Scope, memory::Memory};
use serde_json::json;
#[test]
fn field_hint_uses_only_visible_evidence_and_yields_after_two_refusals() {
    let m = Mock::default();
    let mut a = Agent::new(m.clone(), "trial".into(), Memory(db_path()), None);
    a.command(&json!({"op":"open"})).unwrap();
    for turn in 0..=4 {
        {
            let mut d = m.0.borrow_mut();
            d.view["rev"] = json!(turn + 1);
            let t = &mut d.view["state_brief"]["trial"];
            t["turn"] = json!(turn);
            t["remaining"] = json!(7 - turn);
            t["legal"] = json!(["等待", "检查索桥"]);
            t["state"]["索桥"] = json!(2);
        }
        let v = a.command(&json!({"op":"observe"})).unwrap();
        if turn < 2 || turn == 4 {
            assert_eq!(v["suggestion"]["choice"], "检查索桥");
            let line = v["suggestion"]["explanation"].as_str().unwrap();
            assert!(line.contains("「索桥」是 2") && !line.contains("PRIVATE"));
            if turn < 2 {
                a.command(&json!({"op":"decline","ticket":v["suggestion"]["ticket"]}))
                    .unwrap();
            }
        } else {
            assert!(v["suggestion"].is_null() && v["companion"].is_null());
        }
    }
}
#[test]
fn local_read_only_rejects_wider_grant_and_status_has_no_hub_effect() {
    let m = Mock::default();
    let mut a =
        Agent::new(m.clone(), "trial".into(), Memory(db_path()), None).local_policy(true, false);
    assert_eq!(
        a.command(&json!({"op":"status"})).unwrap()["connected"],
        false
    );
    assert!(m.0.borrow().calls.is_empty());
    assert_eq!(
        a.command(&json!({"op":"open"})),
        Err("read_only_scope_mismatch")
    );
    let d = m.0.borrow();
    assert_eq!(
        d.calls[0].1["requested_scope"],
        json!({"allow_chat":false,"permitted_methods":{"#40":[]}})
    );
    assert_eq!(d.calls.last().unwrap().0, "session.close");
}
#[test]
fn memory_off_neither_uses_nor_erases_existing_facts() {
    let m = Mock::default();
    let ns = Scope::authorized("trial", &m.0.borrow().auth)
        .unwrap()
        .namespace;
    let path = db_path();
    let original = Memory(path.clone());
    original.save(&ns, "style", "quiet", true).unwrap();
    let mut a = Agent::new(m, "trial".into(), Memory(path), None).local_policy(false, false);
    a.command(&json!({"op":"open"})).unwrap();
    // Despite existing quiet preference the opening uses the normal voice.
    assert_eq!(
        a.command(&json!({"op":"presence","value":"timely","consent":true})),
        Err("memory_disabled")
    );
    a.command(&json!({"op":"presence","value":"timely"}))
        .unwrap();
    assert_eq!(
        a.command(&json!({"op":"observe"})).unwrap()["chat_delivered"],
        true
    );
    for op in ["memory", "remember", "forget"] {
        assert_eq!(
            a.command(&json!({"op":op,"key":"style","value":"warm","consent":true})),
            Err("memory_disabled")
        );
    }
    assert_eq!(
        original.get(&ns, "style").unwrap().as_deref(),
        Some("quiet")
    );
}
#[test]
fn chat_scope_is_not_implied_by_move_scope() {
    let m = Mock::default();
    m.0.borrow_mut().auth["frozen_scope"]["allow_chat"] = json!(false);
    seal(&mut m.0.borrow_mut().auth);
    let mut a = Agent::new(m.clone(), "trial".into(), Memory(db_path()), None);
    a.command(&json!({"op":"open"})).unwrap();
    for status in ["playing", "won"] {
        let mut data = m.0.borrow_mut();
        data.view["state_brief"]["trial"]["status"] = json!(status);
        if status == "won" {
            data.view["rev"] = json!(2);
        }
        drop(data);
        let r = a.command(&json!({"op":"observe"})).unwrap();
        assert!(r["companion"].is_null() && r["chat_delivered"] == false);
        assert_eq!(r["suggestion"].is_object(), status == "playing");
    }
    assert!(!m
        .0
        .borrow()
        .calls
        .iter()
        .any(|(op, _)| op == "chat.send" || op == "queue.submit"));
}
#[test]
fn gates_public_projection_and_schema() {
    let (a, c) = wire();
    let scope = Scope::authorized("trial", &a).unwrap();
    assert_eq!(scope.project(&c).unwrap().legal.len(), 2);
    let mut b = a.clone();
    b["capability_table"][0]["name"] = json!("different");
    assert!(Scope::authorized("trial", &b).is_err());
    for key in ["capability_table_digest", "slot_id", "rev", "epoch"] {
        let mut v = c.clone();
        v[key] = json!("wrong");
        assert!(scope.project(&v).is_err())
    }
    let mut b = a;
    b["frozen_scope"]["permitted_methods"] = json!({});
    seal(&mut b);
    assert!(Scope::authorized("trial", &b)
        .unwrap()
        .project(&c)
        .unwrap()
        .legal
        .is_empty());
    for field in ["readiness", "actor", "method_id", "targets"] {
        let mut v = c.clone();
        v["active_methods"][0][field] = json!("not_granted");
        assert!(scope.project(&v).unwrap().legal.is_empty())
    }
}
#[test]
fn advice_only_rechecks_and_unknown_never_replays() {
    let m = Mock::default();
    let mut a = Agent::new(m.clone(), "trial".into(), Memory(db_path()), None);
    a.command(&json!({"op":"open"})).unwrap();
    a.command(&json!({"op":"presence","value":"timely"}))
        .unwrap();
    let observe = json!({"op":"observe"});
    let first = a.command(&observe).unwrap();
    assert!(first["chat_delivered"] == true && !first.to_string().contains("PRIVATE"));
    let ticket = first["suggestion"]["ticket"].clone();
    assert!(!m
        .0
        .borrow()
        .calls
        .iter()
        .any(|(op, _)| op == "queue.submit"));
    m.0.borrow_mut().view["rev"] = json!(2);
    assert_eq!(
        a.command(&json!({"op":"confirm","ticket":ticket})),
        Err("stale_context")
    );
    let next = a.command(&observe).unwrap();
    m.0.borrow_mut().mode = "unknown";
    let cmd = json!({"op":"confirm","ticket":next["suggestion"]["ticket"]});
    assert_eq!(a.command(&cmd), Err("outcome_unknown"));
    assert!(a.command(&cmd).is_err());
    assert!(a.command(&observe).unwrap()["suggestion"].is_null());
    m.0.borrow_mut().mode = "bad";
    assert_eq!(a.command(&json!({"op":"receipt"})), Err("outcome_unknown"));
    m.0.borrow_mut().mode = "success";
    assert_eq!(
        a.command(&json!({"op":"receipt"})).unwrap()["queue_state"],
        "completed"
    );
    assert!(a.command(&observe).unwrap()["suggestion"].is_null());
    assert_eq!(
        m.0.borrow()
            .calls
            .iter()
            .filter(|(x, _)| x == "queue.submit")
            .count(),
        1
    );
}
#[test]
fn decline_stays_silent_across_same_turn_revision() {
    let m = Mock::default();
    let mut a = Agent::new(m.clone(), "trial".into(), Memory(db_path()), None);
    a.command(&json!({"op":"open"})).unwrap();
    let observe = json!({"op":"observe"});
    let old = a.command(&observe).unwrap()["suggestion"]["ticket"].clone();
    assert_eq!(
        a.command(&json!({"op":"decline","ticket":"wrong"})),
        Err("invalid_confirmation")
    );
    a.command(&json!({"op":"decline","ticket":old})).unwrap();
    m.0.borrow_mut().view["rev"] = json!(2);
    let same = a.command(&observe).unwrap();
    assert!(same["suggestion"].is_null() && same["companion"].is_null());
    assert_eq!(
        a.command(&json!({"op":"confirm","ticket":old})),
        Err("no_suggestion")
    );
    {
        let mut d = m.0.borrow_mut();
        d.view["rev"] = json!(3);
        d.view["state_brief"]["trial"]["turn"] = json!(1);
        d.view["state_brief"]["trial"]["legal"] = json!(["新选择"]);
    }
    let new = a.command(&observe).unwrap();
    assert_eq!(new["suggestion"]["choice"], "新选择");
    assert!(new["suggestion"]["ticket"] != old && new["companion"].is_null());
    assert!(!m
        .0
        .borrow()
        .calls
        .iter()
        .any(|(op, _)| op == "queue.submit"));
}
#[test]
fn matching_confirmation_reuses_only_original_queue() {
    let m = Mock::default();
    let mut a = Agent::new(m.clone(), "trial".into(), Memory(db_path()), None);
    a.command(&json!({"op":"open"})).unwrap();
    let first = a.command(&json!({"op":"observe"})).unwrap();
    m.0.borrow_mut().mode = "prompt";
    let r = a
        .command(&json!({"op":"confirm","ticket":first["suggestion"]["ticket"]}))
        .unwrap();
    assert_eq!(r["step_state"], "succeeded");
    let d = m.0.borrow();
    let seq = &d.calls[d.calls.len() - 4..];
    assert_eq!(seq[1].0, "matching_hub_confirmation");
    assert_eq!(seq[2].0, "session.heartbeat");
    assert_eq!(seq[0], seq[3]);
    assert_eq!(seq[0].1, seq[1].1);
}
