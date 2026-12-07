use super::fixture::{db_path, Mock};
use g2a_companion_core::{agent::Agent, context::Scope, memory::Memory};
use g2a_origin::jcs::{digest_sha256, parse_strict_json};
use serde_json::json;

const WEB: &str = "slot-web-hybrid";

#[test]
fn workshop_only_reports_authorized_public_observations() {
    let m = Mock::default();
    let trial_ns = Scope::authorized("trial", &m.0.borrow().auth)
        .unwrap()
        .namespace;
    {
        let mut d = m.0.borrow_mut();
        let caps = json!([{"method_id":"#01","name":"move_to","description":"public prop",
            "permitted_actors":["companion"],"params_schema":{"type":"object","required":["target_id"],"properties":{"target_id":{"type":"string"}}},"sustained":true,"risk_flags":[],"default_policy":"allow"}]);
        let digest =
            digest_sha256("g2a.cap.v1", &parse_strict_json(&caps.to_string()).unwrap()).unwrap();
        d.auth["capability_table"] = caps;
        d.auth["capability_table_digest"] = json!(digest);
        let f = &mut d.auth["frozen_scope"];
        f["slot_id"] = json!(WEB);
        f["capability_table_digest"] = json!(digest);
        f["allow_chat"] = json!(false);
        f["permitted_methods"] = json!({});
        super::fixture::seal(&mut d.auth);
        assert_ne!(Scope::authorized(WEB, &d.auth).unwrap().namespace, trial_ns);
        d.view = json!({"slot_id":WEB,"capability_table_digest":digest,"epoch":1,"rev":1,"active_methods":[],
            "state_brief":{"spatial":{"companion_pos":[260,340],"visible_props":[{"id":"chest_right","opened":false}]},
            "workshop":{"line_A_status":"running","gold":120,"timber":15,"extra":"not_for_output"}}});
    }
    let path = db_path();
    let mut a =
        Agent::new(m.clone(), WEB.into(), Memory(path.clone()), None).local_policy(false, false);
    assert!(a.command(&json!({"op":"observe"})).is_err());
    a.command(&json!({"op":"open"})).unwrap();
    assert_eq!(
        m.0.borrow().calls[0].1["requested_scope"],
        json!({"allow_chat":false,"permitted_methods":{"#01":[]}})
    );
    let pull = json!({"op":"observe"});
    let v = a.command(&pull).unwrap();
    assert_eq!(
        v["public"],
        json!({"visible_chests":1,"opened_chests":0,"gold":120,"timber":15})
    );
    assert_eq!(v["status"], "running");
    assert_eq!(v["mode"], "read_only");
    assert!(
        v["suggestion"].is_null()
            && v["turn"].is_null()
            && !v.to_string().contains("not_for_output")
    );
    m.0.borrow_mut().view["state_brief"]["workshop"] =
        json!({"line_A_status":"halted_no_material","timber":0,"gold":120});
    m.0.borrow_mut().view["rev"] = json!(2);
    let halted = a.command(&pull).unwrap();
    assert!(halted["local_note"].as_str().unwrap().contains("缺料"));
    assert_eq!(halted["chat_delivered"], false);
    m.0.borrow_mut().view["state_brief"]["spatial"] = json!({});
    assert_eq!(a.command(&pull), Err("public_workshop_unavailable"));
    m.0.borrow_mut().view["slot_id"] = json!("trial");
    assert_eq!(a.command(&pull), Err("context_mismatch"));
    assert_eq!(
        a.command(&json!({"op":"confirm","ticket":"unused"})),
        Err("read_only")
    );
    assert_eq!(
        a.command(&json!({"op":"remember","consent":true})),
        Err("read_only")
    );
    assert!(!path.exists());
    assert!(m.0.borrow().calls.iter().all(|(op, _)| matches!(
        op.as_str(),
        "session.authorize" | "context.pull" | "session.heartbeat"
    )));
}

#[test]
fn other_slots_never_get_trial_authority() {
    let m = Mock::default();
    let mut a = Agent::new(m.clone(), "other".into(), Memory(db_path()), None);
    assert_eq!(a.command(&json!({"op":"open"})), Err("unsupported_game"));
    assert!(m.0.borrow().calls.is_empty());
}
