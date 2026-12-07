use super::fixture::{active, db_path, Mock};
use g2a_companion_core::{agent::Agent, memory::Memory};
use serde_json::json;

#[test]
fn uncertain_grants_clear_the_session_but_not_approved_memory() {
    let m = Mock::default();
    let path = db_path();
    let mut agent = Agent::new(m.clone(), "trial".into(), Memory(path.clone()), None);
    let open = json!({"op":"open"});
    agent.command(&open).unwrap();
    agent
        .command(&json!({"op":"remember","key":"style","value":"quiet","consent":true}))
        .unwrap();
    for (key, value, op) in [
        ("state", json!("disconnected_grace"), "memory"),
        ("state", json!("unknown"), "remember"),
        ("ready", json!(false), "forget"),
        ("scope_digest", json!("other"), "ask_retry"),
        ("ready", json!(null), "confirm"),
        ("lease_deadline_ms", json!(0), "observe"),
        ("state", json!(null), "health"),
    ] {
        let ticket =
            agent.command(&json!({"op":"observe"})).unwrap()["suggestion"]["ticket"].clone();
        let mut reply = active(&m.0.borrow().auth);
        if value.is_null() {
            reply.as_object_mut().unwrap().remove(key);
        } else {
            reply[key] = value;
        }
        m.0.borrow_mut().proof = Some(reply);
        let result = agent
            .command(&json!({"op":op,"ticket":ticket,"key":"style","value":"warm","consent":true}));
        if op == "health" {
            assert_eq!(result.unwrap()["session"], "needs_grant");
        } else {
            assert_eq!(result.unwrap_err(), "permission_denied");
        }
        let health = agent.command(&json!({"op":"health"})).unwrap();
        assert_eq!(health["lifecycle"], "grant_lost");
        assert_eq!(health["authorized"], false);
        assert!(!health.to_string().contains("quiet"));
        assert_eq!(
            agent.command(&json!({"op":"memory"})).unwrap_err(),
            "not_connected"
        );
        m.0.borrow_mut().proof = None;
        m.0.borrow_mut().auth["session_id"] = json!(format!("fresh-{op}"));
        agent.command(&open).unwrap();
        assert_eq!(
            agent
                .command(&json!({"op":"confirm","ticket":ticket}))
                .unwrap_err(),
            "no_suggestion"
        );
        assert_eq!(
            agent.command(&json!({"op":"memory"})).unwrap()["style"],
            "quiet"
        );
    }
    assert!(!m
        .0
        .borrow()
        .calls
        .iter()
        .any(|(op, _)| op == "queue.submit"));
    std::fs::remove_file(path).unwrap();
}
