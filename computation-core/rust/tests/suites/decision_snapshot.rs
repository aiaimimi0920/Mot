use super::fixture::{db_path, Mock};
use g2a_companion_core::{agent::Agent, memory::Memory};
use serde_json::json;

#[test]
fn mandatory_load_is_conditional_and_rechecked_before_confirmation() {
    let h = Mock::default();
    let path = db_path();
    let mut agent = Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None);
    agent.command(&json!({"op":"open"})).unwrap();
    h.0.borrow_mut().view["state_brief"]["trial"] = json!({
        "turn":4,"remaining":2,"status":"playing","legal":["发车","装药箱","装冰箱"],
        "objective":"货车最多承重七；码头需要一药箱和一冰箱，发车后不能补装。",
        "state":{"药箱":1,"冰箱":0,"发车":0,"重量":4,"_冰箱重量":2}
    });
    let ask = json!({"op":"ask_next"});
    let observe = json!({"op":"observe"});
    let answer = agent.command(&ask).unwrap();
    assert_eq!(answer["choice"], "装冰箱");
    assert!(answer["why"].as_str().unwrap().contains("确认不超重"));
    assert!(answer.get("ticket").is_none());
    let offer = agent.command(&observe).unwrap()["suggestion"].clone();
    assert_eq!(offer["choice"], answer["choice"]);
    assert_eq!(offer["explanation"], answer["why"]);
    h.0.borrow_mut().view["state_brief"]["trial"]["state"]["_冰箱重量"] = json!(9);
    assert_eq!(agent.command(&observe).unwrap()["suggestion"], offer);
    h.0.borrow_mut().view["state_brief"]["trial"]["state"]["重量"] = json!(7);
    assert_eq!(
        agent.command(&json!({"op":"confirm","ticket":offer["ticket"]})),
        Err("stale_context")
    );
    assert!(agent.command(&ask).unwrap()["choice"].is_null());
    assert!(agent.command(&observe).unwrap()["suggestion"].is_null());
    assert!(!path.exists());
    assert!(!h.0.borrow().calls.iter().any(|(op, _)| matches!(
        op.as_str(),
        "chat.send" | "queue.submit" | "matching_hub_confirmation"
    )));
}

#[test]
fn unresolved_reservation_cannot_mint_or_reuse_a_finishing_ticket() {
    let h = Mock::default();
    let path = db_path();
    let mut a = Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None);
    a.command(&json!({"op":"open"})).unwrap();
    let ask = json!({"op":"ask_next"});
    let observe = json!({"op":"observe"});
    h.0.borrow_mut().view["state_brief"]["trial"] = json!({
        "turn":1,"remaining":3,"status":"playing","legal":["灌满","封桶"],
        "objective":"大桶三升，小桶一升；小桶装满后不可再舀。留三升在大桶并封桶。",
        "state":{"大桶":2,"小桶":0,"封条":0}
    });
    assert_eq!(a.command(&ask).unwrap()["choice"], "灌满");
    h.0.borrow_mut().view["state_brief"]["trial"]["state"]["大桶"] = json!(3);
    let offer = a.command(&observe).unwrap()["suggestion"].clone();
    assert_eq!(offer["choice"], "封桶");
    assert!(offer["ticket"].is_string());
    // Same buttons and revision; the new objective no longer defines readiness.
    h.0.borrow_mut().view["state_brief"]["trial"]["objective"] =
        json!("要在第四拍交接前留出一人检查容器。");
    assert_eq!(
        a.command(&json!({"op":"confirm","ticket":offer["ticket"]})),
        Err("stale_context")
    );
    for (rev, legal) in [(2, json!(["灌满", "封桶"])), (3, json!(["封桶"]))] {
        h.0.borrow_mut().view["rev"] = json!(rev);
        h.0.borrow_mut().view["state_brief"]["trial"]["legal"] = legal;
        let answer = a.command(&ask).unwrap();
        assert!(answer["choice"].is_null() && answer["why"].as_str().unwrap().contains("不能确认"));
        assert!(a.command(&observe).unwrap()["suggestion"].is_null());
    }
    assert!(!path.exists());
    assert!(!h.0.borrow().calls.iter().any(|(op, _)| matches!(
        op.as_str(),
        "chat.send" | "queue.submit" | "matching_hub_confirmation"
    )));
}

#[test]
fn held_out_heat_source_recovers_cold_only_while_both_consumers_need_it() {
    let h = Mock::default();
    let path = db_path();
    let mut a = Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None);
    a.command(&json!({"op":"open"})).unwrap();
    h.0.borrow_mut().view["state_brief"]["trial"] = json!({
        "turn":6,"status":"playing","remaining":1,"legal":["电热","冷交换","排冷制热"],
        "objective":"制冰柜需五格冷量，暖房需三格热量。共享换热器制热会把冷转入制冰柜舱，单独排冷则丢失。",
        "state":{"供电":2,"冷":4,"热":2}
    });
    let ask = json!({"op":"ask_next"});
    let answer = a.command(&ask).unwrap();
    assert_eq!(answer["choice"], "冷交换");
    assert!(answer["why"].as_str().unwrap().contains("还得看下一拍"));
    assert!(answer.get("ticket").is_none());
    h.0.borrow_mut().view["state_brief"]["trial"]["remaining"] = json!(0);
    assert!(a.command(&ask).unwrap()["choice"].is_null());
    assert!(!path.exists());
    assert!(!h
        .0
        .borrow()
        .calls
        .iter()
        .any(|(op, _)| matches!(op.as_str(), "chat.send" | "queue.submit")));
}

// Holdout at the normal Agent entry, not a row in the catalog or in the
// rule's unit test: reversed ingredient order, partial stock and larger quotas.
#[test]
fn split_recipe_transfers_to_a_partially_filled_splice_order() {
    let h = Mock::default();
    let path = db_path();
    let mut a = Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None);
    a.command(&json!({"op":"open"})).unwrap();
    h.0.borrow_mut().view["state_brief"]["trial"] = json!({
        "turn":4,"status":"playing","remaining":2,"legal":["压端","对分"],
        "objective":"线卷可分两跳线或一长缆。配线盘需要五个跳线和三个长缆。",
        "state":{"线卷":1,"跳线":3,"长缆":3,"配线盘":0}
    });
    let ask = json!({"op":"ask_next"});
    let answer = a.command(&ask).unwrap();
    assert_eq!(answer["choice"], "对分");
    assert!(answer.get("ticket").is_none());
    h.0.borrow_mut().view["state_brief"]["trial"]["state"]["跳线"] = json!(4);
    assert!(a.command(&ask).unwrap()["choice"].is_null());
    assert!(!path.exists());
    assert!(!h
        .0
        .borrow()
        .calls
        .iter()
        .any(|(op, _)| matches!(op.as_str(), "chat.send" | "queue.submit")));
}

#[test]
fn draft_binds_public_basis_not_only_the_enabled_buttons() {
    let h = Mock::default();
    let path = db_path();
    let mut agent = Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None);
    agent.command(&json!({"op":"open"})).unwrap();
    {
        let mut d = h.0.borrow_mut();
        let t = &mut d.view["state_brief"]["trial"];
        t["objective"] = json!("库存至少保留两份。");
        t["state"] = json!({"库存":3});
        t["remaining"] = json!(4);
        t["legal"] = json!(["等候", "整理库存"]);
    }
    let observe = json!({"op":"observe"});
    assert!(agent.command(&observe).unwrap()["suggestion"].is_null());
    h.0.borrow_mut().view["state_brief"]["trial"]["objective"] = json!("看看当前库存。");
    let first = agent.command(&observe).unwrap()["suggestion"].clone();
    assert_eq!(first["choice"], "整理库存");
    // Unknown wire metadata is deliberately not decision evidence.
    h.0.borrow_mut().view["state_brief"]["trial"]["unused"] = json!("synthetic");
    h.0.borrow_mut().view["state_brief"]["trial"]["state"]["_fixture"] = json!(91);
    assert_eq!(agent.command(&observe).unwrap()["suggestion"], first);
    // Same menu/turn/revision, but not the same reason the player was shown.
    h.0.borrow_mut().view["state_brief"]["trial"]["state"]["库存"] = json!(2);
    let next = agent.command(&observe).unwrap()["suggestion"].clone();
    assert_eq!(next["choice"], first["choice"]);
    assert_ne!(next["ticket"], first["ticket"]);
    assert_ne!(next["explanation"], first["explanation"]);
    h.0.borrow_mut().view["state_brief"]["trial"]["remaining"] = json!(2);
    assert_eq!(
        agent.command(&json!({"op":"confirm","ticket":next["ticket"]})),
        Err("stale_context")
    );
    assert!(!h
        .0
        .borrow()
        .calls
        .iter()
        .any(|(op, _)| matches!(op.as_str(), "chat.send" | "queue.submit")));
    assert!(!path.exists());
}

#[test]
fn asking_retires_changed_offer_without_minting_one_or_remembering_the_query() {
    let h = Mock::default();
    let path = db_path();
    let mut a = Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None);
    a.command(&json!({"op":"open"})).unwrap();
    let ticket = a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["ticket"].clone();
    assert!(ticket.is_string());
    h.0.borrow_mut().view["state_brief"]["trial"]["objective"] = json!("库存最多两件。");
    let ask = a.command(&json!({"op":"ask_next"})).unwrap();
    assert!(ask["choice"].is_null() && ask.get("ticket").is_none());
    h.0.borrow_mut().view["state_brief"]["trial"]
        .as_object_mut()
        .unwrap()
        .remove("objective");
    assert_eq!(
        a.command(&json!({"op":"confirm","ticket":ticket})),
        Err("no_suggestion")
    );
    assert!(!path.exists());
    assert!(!h
        .0
        .borrow()
        .calls
        .iter()
        .any(|(op, _)| matches!(op.as_str(), "chat.send" | "queue.submit")));
}

// A menu refresh can arrive before the board revision changes. The player
// should not be able to confirm an offer from the old menu in that gap.
#[test]
fn menu_only_refresh_rechecks_the_old_offer_before_confirming() {
    for reordered in [false, true] {
        let h = Mock::default();
        let path = db_path();
        let mut a = Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None);
        a.command(&json!({"op":"open"})).unwrap();
        h.0.borrow_mut().view["state_brief"]["trial"] = json!({
            "turn":4,"remaining":2,"status":"playing",
            "legal":["发车","装药箱","装冰箱"],
            "objective":"货车最多承重七；码头需要一药箱和一冰箱，发车后不能补装。",
            "state":{"药箱":1,"冰箱":0,"发车":0,"重量":4}
        });
        let observe = json!({"op":"observe"});
        let first = a.command(&observe).unwrap()["suggestion"].clone();
        assert_eq!(first["choice"], "装冰箱");
        assert!(first["ticket"].is_string());
        h.0.borrow_mut().view["state_brief"]["trial"]["legal"] = if reordered {
            json!(["装冰箱", "发车", "装药箱"])
        } else {
            json!(["发车", "装药箱"])
        };
        let confirm = json!({"op":"confirm","ticket":first["ticket"]});
        assert_eq!(a.command(&confirm), Err("stale_context"));
        assert_eq!(a.command(&confirm), Err("no_suggestion"));

        let ask_op = json!({"op":"ask_next"});
        assert_eq!(a.command(&ask_op), Err("stale_context"));
        assert_eq!(a.command(&observe), Err("stale_context"));

        // Once the producer publishes a fresh revision, the new public
        // menu is authoritative. The old ticket is not resurrected.
        h.0.borrow_mut().view["rev"] = json!(2);
        let ask = a.command(&ask_op).unwrap();
        assert!(ask.get("ticket").is_none());
        let next = a.command(&observe).unwrap()["suggestion"].clone();
        if reordered {
            // A fully grounded recommendation is independent of button order,
            // even though its confirmation is bound to the exact snapshot.
            assert_eq!(ask["choice"], first["choice"]);
            assert_eq!(next["choice"], first["choice"]);
            assert_eq!(next["explanation"], first["explanation"]);
            assert!(next["ticket"].is_string());
            assert_ne!(next["ticket"], first["ticket"]);
        } else {
            assert!(ask["choice"].is_null());
            assert!(next.is_null());
        }
        assert!(!path.exists());
        assert!(!h.0.borrow().calls.iter().any(|(op, _)| matches!(
            op.as_str(),
            "chat.send" | "queue.submit" | "matching_hub_confirmation"
        )));
    }
}
