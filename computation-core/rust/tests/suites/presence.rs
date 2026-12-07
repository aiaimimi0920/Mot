use super::fixture::{db_path, seal, Mock};
use g2a_companion_core::{agent::Agent, memory::Memory};
use serde_json::json;

#[test]
fn saved_permission_does_not_follow_a_player_switch_or_unknown_identity() {
    let h = Mock::default();
    let path = db_path();
    let mut a = Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None);
    let open = json!({"op":"open"});
    a.command(&open).unwrap();
    a.command(&json!({"op":"presence","value":"timely","consent":true}))
        .unwrap();
    let db =
        rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let row: (i64, String, String) = db
        .query_row("SELECT count(*),k,v FROM facts", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap();
    assert_eq!(row, (1, "presence".into(), "timely".into()));
    drop(db);
    a.tick().unwrap();
    h.0.borrow_mut().mode = "revoked";
    assert_eq!(a.tick(), Err("revoked"));
    h.0.borrow_mut().mode = "success";
    let before = h.0.borrow().calls.len();
    for player in [Some("second"), None] {
        {
            let mut d = h.0.borrow_mut();
            d.auth["frozen_scope"]["player_id"] = json!(player);
            seal(&mut d.auth);
        }
        if player.is_some() {
            a.command(&open).unwrap();
            a.tick().unwrap(); // silent baseline after revocation
            h.0.borrow_mut().view["rev"] = json!(2);
            h.0.borrow_mut().view["state_brief"]["trial"]["status"] = json!("lost");
            a.tick().unwrap(); // a genuine new cue must also be silent
            a.command(&json!({"op":"close"})).unwrap();
        } else {
            assert!(a.command(&open).is_err());
            a.tick().unwrap();
        }
    }
    assert!(!h.0.borrow().calls[before..]
        .iter()
        .any(|(op, _)| matches!(op.as_str(), "chat.send" | "queue.submit")));
    std::fs::remove_file(path).unwrap();
}
