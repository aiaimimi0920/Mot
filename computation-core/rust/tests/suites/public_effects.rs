use super::fixture::Mock;
use g2a_companion_core::{agent::Agent, memory::Memory};
use serde_json::{json, Value};
mod evidence;
mod godot;

fn load(delta: i64) -> Value {
    json!({"status":"playing","turn":1,"remaining":3,
        "objective":"货车最多承重三；码头需要一重箱和一轻箱，发车后不能补装。",
        "legal":["发车","装轻箱","装重箱"],"state":{"重量":1,"轻箱":1,"重箱":0,"发车":0},
        "visible_effects":{"kind":"gauge_caps_v1","for_turn":1,
            "checks":[{"gauge":"重量","start":1,"max":3,"phase":"action"}],
            "changes":[{"choice":"装重箱","gauge":"重量","phase":"action","delta":delta}]}})
}

fn water(phase: &str) -> Value {
    json!({"status":"playing","turn":2,"remaining":4,"objective":"给储罐补水。",
        "legal":["进水"],"state":{"水":2},
        "visible_effects":{"kind":"gauge_caps_v1","for_turn":2,
            "checks":[{"gauge":"水","start":2,"max":3,"phase":phase}],
            "changes":[{"choice":"进水","gauge":"水","phase":"action","delta":2},
                       {"choice":"进水","gauge":"水","phase":"end","delta":-1}]}})
}

fn session(t: Value, run: impl FnOnce(&Mock, &mut Agent<Mock>)) {
    let h = Mock::default();
    h.0.borrow_mut().view["state_brief"]["trial"] = t;
    let path = super::fixture::db_path();
    let mut a = Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None);
    a.command(&json!({"op":"open"})).unwrap();
    run(&h, &mut a);
    assert!(!path.exists());
    assert!(h.0.borrow().calls.iter().all(|(op, _)| matches!(
        op.as_str(),
        "session.authorize" | "session.heartbeat" | "context.pull"
    )));
}

fn check(t: Value, choice: Option<&str>, expected: &str) {
    session(t, |_, a| {
        let ask = a.command(&json!({"op":"ask_next"})).unwrap();
        let watch = a.command(&json!({"op":"observe"})).unwrap();
        assert_eq!(ask["choice"], json!(choice), "{ask}");
        assert!(ask.get("ticket").is_none());
        assert!(ask["why"].as_str().unwrap().contains(expected), "{ask}");
        assert!(!format!("{ask}{watch}").contains("PRIVATE"));
        let card = &watch["suggestion"];
        if choice.is_some() {
            assert_eq!(card["choice"], ask["choice"]);
            assert_eq!(card["explanation"], ask["why"]);
            assert!(card["ticket"].is_string());
        } else {
            assert!(ask["reply"].is_null() && card.is_null());
            assert_eq!(watch["advice_explanation"], ask["why"]);
        }
    });
}

#[test]
fn same_choices_opposite_caps_and_phase_dependent_overflow() {
    check(load(2), Some("装重箱"), "正好达到上限 3");
    check(load(3), None, "操作后读数会到 4");
    check(water("action"), None, "超过上限 3");
    check(water("end"), Some("进水"), "拍末读数为 3");
    check(load(1), Some("装重箱"), "低于上限 3");
}

#[test]
fn semantic_snapshot_ignores_row_order_but_refuses_a_changed_check_phase() {
    session(water("end"), |h, a| {
        let observe = json!({"op":"observe"});
        let card = a.command(&observe).unwrap()["suggestion"].clone();
        assert!(card["ticket"].is_string());
        h.0.borrow_mut().view["state_brief"]["trial"]["visible_effects"]["changes"]
            .as_array_mut()
            .unwrap()
            .reverse();
        assert_eq!(a.command(&observe).unwrap()["suggestion"], card);
        h.0.borrow_mut().view["state_brief"]["trial"] = water("action");
        let answer = a.command(&json!({"op":"ask_next"})).unwrap();
        assert!(answer["choice"].is_null());
        assert_eq!(
            a.command(&json!({"op":"confirm","ticket":card["ticket"]})),
            Err("no_suggestion")
        );
    });
}

#[test]
fn every_checked_gauge_needs_evidence_in_order_including_explicit_zero() {
    let mut t = water("end");
    t["state"]["压力"] = json!(1);
    t["visible_effects"]["checks"]
        .as_array_mut()
        .unwrap()
        .push(json!({"gauge":"压力","start":1,"max":2,"phase":"end"}));
    let steps = t["visible_effects"]["changes"].as_array_mut().unwrap();
    steps.push(json!({"choice":"进水","gauge":"压力","phase":"end","delta":0}));
    check(t.clone(), None, "缺少");
    t["visible_effects"]["changes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"choice":"进水","gauge":"压力","phase":"action","set_to":2}));
    check(t.clone(), Some("进水"), "2 项读数");
    t["visible_effects"]["changes"][3]["set_to"] = json!(3);
    check(t, None, "超过上限 2");
}

#[test]
fn malformed_stale_private_or_contradictory_evidence_never_falls_through() {
    for (pointer, value) in [
        ("/kind", json!("PRIVATE")),
        ("/for_turn", json!(5)),
        ("/checks/0/start", json!(0)),
        ("/checks/0/phase", json!("before")),
        ("/checks/0/max", json!(4)), // disagrees with public brief
        ("/checks/0/gauge", json!("_PRIVATE")),
        ("/changes/0/choice", json!("PRIVATE")),
        ("/changes/0/choice", json!("装轻箱")), // not the proposed action
        ("/changes/0/delta", json!(1.5)),
        ("/changes/0/delta", json!(i64::MAX)),
        ("/changes/0/delta", Value::Null),
    ] {
        let mut t = load(2);
        t["state"]["_PRIVATE"] = json!(1);
        *t["visible_effects"].pointer_mut(pointer).unwrap() = value;
        check(t, None, "预览");
    }
    let mut t = water("end");
    t["visible_effects"]["checks"][0]
        .as_object_mut()
        .unwrap()
        .remove("phase");
    check(t, None, "不完整");
    let mut t = water("end");
    t["visible_effects"]["changes"][0]["set_to"] = json!(2);
    check(t, None, "不完整");
    let mut t = water("end");
    t["visible_effects"]["changes"][1] = t["visible_effects"]["changes"][0].clone();
    check(t, None, "不完整");
    let mut t = water("end");
    t["visible_effects"]["changes"]
        .as_array_mut()
        .unwrap()
        .pop();
    check(t, None, "缺少");
}

#[test]
fn same_revision_preview_is_part_of_confirmation_not_a_sticky_prediction() {
    let observe = json!({"op":"observe"});
    for event in ["delta", "withdraw", "rev", "epoch", "revoked"] {
        session(load(2), |h, a| {
            let card = a.command(&observe).unwrap()["suggestion"].clone();
            assert!(card["ticket"].is_string());
            assert_eq!(a.command(&observe).unwrap()["suggestion"], card);
            {
                let mut d = h.0.borrow_mut();
                match event {
                    "delta" => d.view["state_brief"]["trial"] = load(3),
                    "withdraw" => {
                        d.view["state_brief"]["trial"]
                            .as_object_mut()
                            .unwrap()
                            .remove("visible_effects");
                    }
                    "revoked" => d.mode = "revoked",
                    _ => d.view[event] = json!(2),
                }
            }
            let confirm = json!({"op":"confirm","ticket":card["ticket"]});
            if event == "revoked" {
                assert_eq!(a.command(&confirm), Err("revoked"));
                assert_eq!(a.command(&observe), Err("not_connected"));
                return;
            }
            assert_eq!(a.command(&confirm), Err("stale_context"));
            if event == "withdraw" {
                let fresh = a.command(&observe).unwrap()["suggestion"].clone();
                assert_ne!(fresh["ticket"], card["ticket"]);
                assert!(fresh["explanation"].as_str().unwrap().contains("先核对"));
                assert!(!fresh.to_string().contains("预览"));
            }
        });
    }
}

#[test]
fn no_preview_can_supply_an_unverified_prerequisite_or_a_permission() {
    let mut t = water("end");
    t["objective"] = json!("要在第四拍交接前留出一人检查容器。");
    check(t, None, "提前预留");
    session(load(2), |h, a| {
        h.0.borrow_mut().view["active_methods"] = json!([]);
        let answer = a.command(&json!({"op":"ask_next"})).unwrap();
        assert!(answer["choice"].is_null() && !answer.to_string().contains("预览"));
        assert!(a.command(&json!({"op":"observe"})).unwrap()["suggestion"].is_null());
    });
}

#[test]
fn legacy_ambiguous_adjustments_and_recipes_explain_why_without_an_offer() {
    check(
        json!({"status":"playing","turn":1,"remaining":3,"legal":["微调","蓄力","起跳"],
        "state":{"力":2},"objective":"起跳时蓄力决定落点，三至四为平台，落空结束。"}),
        None,
        "力度",
    );
    check(
        json!({"status":"playing","turn":1,"remaining":3,"legal":["浓浆","底液","封缸"],
        "state":{"水":0,"色素":3,"封缸":0},"objective":"染料浓度是色素与水的比例，订单需要两份水配四份色素。"}),
        None,
        "还差 2 份水、1 份色素",
    );
}

#[test]
fn jump_only_menu_explains_the_public_limit_without_guessing_a_reading() {
    let t = json!({"status":"playing","turn":1,"remaining":3,"legal":["起跳"],
        "state":{},"objective":"起跳时蓄力决定落点，三至四为平台，落空结束。"});
    for (state, expected) in [
        (json!({}), "当前力度或落地状态无法确认"),
        (json!({"力":"3"}), "当前力度或落地状态无法确认"),
        (json!({"力":3,"腾空":1}), "当前力度或落地状态无法确认"),
        (json!({"力":2}), "至少还差 1"),
        (json!({"力":6}), "至少要减 2"),
    ] {
        let mut v = t.clone();
        v["state"] = state;
        check(v, None, expected);
    }
    let mut ready = t;
    ready["state"] = json!({"力":3});
    check(ready, Some("起跳"), "已满足题面");
}

#[test]
fn dye_order_distinguishes_exact_amounts_from_matching_ratio() {
    let t = json!({"status":"playing","turn":1,"remaining":3,"legal":["封缸","底液","浓浆"],
        "objective":"染料浓度是色素与水的比例，订单需要两份水配四份色素。",
        "state":{"水":4,"色素":8,"封缸":0}});
    check(t.clone(), None, "水多了 2 份，色素多了 4 份");
    let mut mixed = t.clone();
    mixed["state"] = json!({"水":3,"色素":2,"封缸":0});
    check(mixed, None, "水多了 1 份，色素还差 2 份");
    let mut exact = t;
    exact["state"] = json!({"水":2,"色素":4,"封缸":0});
    check(exact, Some("封缸"), "已满足题面");
}
