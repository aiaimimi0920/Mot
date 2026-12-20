use super::fixture::{db_path, Mock};
use g2a_companion_core::{agent::Agent, memory::Memory};
use serde_json::{json, Value};
mod declared;
mod feedback;
mod journey;
mod residuals;
mod resources;
mod risk;
mod stages;
mod triggers;

const STORES: &str = "左右仓库存为八和零。小车每次从左仓最多运两箱，实现两仓均衡。";

fn stores(turn: u64, budget: u64, right: u64, button: Option<&str>) -> Value {
    json!({"turn":turn,"status":"playing","remaining":budget-turn,"id":"00-02",
        "objective":STORES,"legal":["退一","运二","运一"],"state":{"左":8-right,"右":right},
        "player_step":{"turn":turn,"choice":button}})
}

fn run(test: impl FnOnce(&Mock, &mut Agent<Mock>)) {
    let h = Mock::default();
    let path = db_path();
    let mut a = Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None)
        .local_policy(false, false);
    a.command(&json!({"op":"open"})).unwrap();
    test(&h, &mut a);
    assert!(!path.exists());
    assert!(!h.0.borrow().calls.iter().any(|(op, _)| op == "chat.send"));
}

fn set(h: &Mock, t: Value) {
    let mut d = h.0.borrow_mut();
    d.view["rev"] = json!(d.view["rev"].as_u64().unwrap() + 1);
    d.view["state_brief"]["trial"] = t;
}

fn observe(a: &mut Agent<Mock>) -> Value {
    a.command(&json!({"op":"observe"})).unwrap()
}

fn compare(a: &mut Agent<Mock>, expected: Option<&str>) -> Value {
    let ask = json!({"op":"ask_next"});
    let reply = a.command(&ask).unwrap();
    assert_eq!(a.command(&ask).unwrap(), reply);
    assert_eq!(reply["choice"], json!(expected), "{reply}");
    assert!(reply.get("ticket").is_none());
    let v = observe(a);
    assert_eq!(reply["observed_change"], v["observed_change"]);
    assert_eq!(v["suggestion"]["choice"], reply["choice"]);
    if expected.is_some() {
        assert_eq!(v["suggestion"]["explanation"], reply["why"]);
        assert!(v["suggestion"]["ticket"].is_string());
    } else {
        assert!(v["suggestion"].is_null());
        assert_eq!(v["advice_explanation"], reply["why"]);
    }
    v
}

fn first_two(h: &Mock, a: &mut Agent<Mock>, budget: u64) {
    set(h, stores(0, budget, 0, None));
    compare(a, Some("运二"));
    set(h, stores(1, budget, 0, Some("运二")));
    let once = compare(a, Some("运二"));
    assert_eq!(observe(a)["suggestion"], once["suggestion"]);
    set(h, stores(2, budget, 0, Some("运二")));
}

#[test]
fn same_public_goal_stall_detour_progress_reversal_and_fresh_route() {
    run(|h, a| {
        first_two(h, a, 6);
        let changed = compare(a, Some("运一"));
        assert_eq!(changed["suggestion"]["reason"], "public_goal_detour");
        assert!(changed["suggestion"]["explanation"]
            .as_str()
            .unwrap()
            .contains("4 拍的走法"));
        let old = &changed["suggestion"]["ticket"];
        assert_eq!(observe(a)["suggestion"]["ticket"], *old);
        for (i, right, button, next, trend) in [
            (3, 1, "运一", "运一", "更接近"),
            (4, 0, "退一", "运二", "更远"),
            (5, 2, "运二", "运二", "更接近"),
        ] {
            set(h, stores(i, 6, right, Some(button)));
            let v = compare(a, Some(next));
            assert_ne!(v["suggestion"]["reason"], "public_goal_detour");
            assert!(v["observed_change"].as_str().unwrap().contains(trend));
            assert_eq!(
                a.command(&json!({"op":"confirm","ticket":old})),
                Err("invalid_confirmation")
            );
        }
        assert!(!h
            .0
            .borrow()
            .calls
            .iter()
            .any(|(op, _)| op == "queue.submit"));
    });
}

#[test]
fn a_different_first_move_is_not_enough_when_the_suffix_needs_the_stalled_button() {
    run(|h, a| {
        first_two(h, a, 5); // three beats left: 1 + 1 + 2 is not a detour
        let blocked = compare(a, None);
        assert!(blocked["advice_explanation"]
            .as_str()
            .unwrap()
            .contains("替代路线"));
        assert_eq!(
            a.command(&json!({"op":"confirm","ticket":"absent"})),
            Err("no_suggestion")
        );
    });
    run(|h, a| {
        for i in 0..=2 {
            let mut t = stores(i, 6, 0, (i > 0).then_some("运二"));
            t["legal"] = json!(["其他", "运二"]);
            set(h, t);
            compare(a, (i < 2).then_some("运二"));
        }
    });
}

#[test]
fn fewer_mismatched_panels_can_require_more_turns_and_lost_edges_stay_lost() {
    run(|h, a| {
        for (i, l, r, button, next) in [
            (0, 0, 1, None, Some("双联")),
            (1, 1, 1, Some("单联"), Some("双联")),
            (2, 1, 1, Some("双联"), Some("双联")),
            (3, 1, 1, Some("双联"), None),
        ] {
            let mut t = stores(i, 7, 0, button);
            t["objective"] = json!("双联开关翻两板，单联只翻左板；两板须一明一暗，左板亮。");
            t["state"] = json!({"左":l,"右":r});
            t["legal"] = json!(["单联", "双联"]);
            set(h, t);
            let v = compare(a, next);
            if i == 1 {
                // One double flip sufficed before; now we need both switches.
                let note = v["observed_change"].as_str().unwrap();
                assert!(note.contains("从 2 块板变为 1 块板"));
                assert!(!note.contains("更接近目标"));
                assert!(v["suggestion"]["explanation"]
                    .as_str()
                    .unwrap()
                    .contains("翻板规则"));
            }
        }
    });
}

#[test]
fn unmodeled_buttons_never_trigger_a_detour_or_hide_real_stalls() {
    run(|h, a| {
        for (i, button) in [
            None,
            Some("等待"),
            Some("等待"),
            Some("运二"),
            Some("等待"),
            Some("运二"),
        ]
        .into_iter()
        .enumerate()
        {
            let mut t = stores(i as u64, 9, 0, button);
            t["legal"] = json!(["运一", "运二", "等待"]);
            set(h, t);
            let v = compare(a, Some(if i == 5 { "运一" } else { "运二" }));
            if i == 5 {
                assert_eq!(v["suggestion"]["reason"], "public_goal_detour");
                assert!(!v["observed_change"].as_str().unwrap().contains("等待"));
            } else {
                assert_eq!(v["suggestion"]["reason"], "public_short_plan");
                assert!(v["suggestion"]["explanation"]
                    .as_str()
                    .unwrap()
                    .contains("两仓均衡"));
            }
        }
    });
}

#[test]
fn discontinuity_releases_exclusions_but_never_revives_a_ticket() {
    for event in ["gap", "rejected", "revoked", "changed"] {
        run(|h, a| {
            first_two(h, a, 6);
            let v = compare(a, Some("运一"));
            let confirm = json!({"op":"confirm","ticket":v["suggestion"]["ticket"]});
            match event {
                "gap" | "revoked" => {
                    h.0.borrow_mut().mode = if event == "gap" { "offline" } else { "revoked" };
                    assert!(a.command(&json!({"op":"observe"})).is_err());
                    h.0.borrow_mut().mode = "success";
                    if event == "revoked" {
                        a.command(&json!({"op":"open"})).unwrap();
                    }
                    assert_eq!(a.command(&confirm), Err("no_suggestion"));
                }
                "rejected" => {
                    h.0.borrow_mut().view["rev"] = json!(1);
                    assert_eq!(a.command(&json!({"op":"observe"})), Err("stale_context"));
                    h.0.borrow_mut().view["rev"] = json!(4);
                    assert_eq!(a.command(&confirm), Err("stale_context"));
                }
                _ => {
                    h.0.borrow_mut().view["state_brief"]["trial"]["remaining"] = json!(3);
                    assert_eq!(a.command(&confirm), Err("stale_context"));
                }
            }
            assert_eq!(observe(a)["suggestion"]["choice"], "运二");
            assert!(!h
                .0
                .borrow()
                .calls
                .iter()
                .any(|(op, _)| op == "queue.submit"));
        });
    }
}

#[test]
fn missing_preview_evidence_still_vetoes_and_no_alternative_is_minted() {
    run(|h, a| {
        first_two(h, a, 6);
        h.0.borrow_mut().view["state_brief"]["trial"]["visible_effects"] = json!({
            "kind":"gauge_caps_v1","for_turn":2,
            "checks":[{"gauge":"右","start":0,"max":1,"phase":"action"}],
            "changes":[{"choice":"运一","gauge":"右","phase":"action","delta":1}]});
        let held = compare(a, None);
        assert!(held["advice_explanation"]
            .as_str()
            .unwrap()
            .contains("预览"));
    });
}

#[test]
fn only_the_fresh_detour_first_edge_is_submitted_once_after_confirmation() {
    run(|h, a| {
        first_two(h, a, 6);
        let v = compare(a, Some("运一"));
        let confirm = json!({"op":"confirm","ticket":v["suggestion"]["ticket"]});
        assert_eq!(a.command(&confirm).unwrap()["queue_state"], "completed");
        assert_eq!(a.command(&confirm), Err("no_suggestion"));
        let data = h.0.borrow();
        let sends: Vec<_> = data
            .calls
            .iter()
            .filter(|(op, _)| op == "queue.submit")
            .collect();
        assert_eq!(sends.len(), 1);
        assert_eq!(
            sends[0].1["steps"],
            json!([{"step_index":0,"method_id":"#40","actor":"player","args":{"choice":"运一"}}])
        );
    });
}
