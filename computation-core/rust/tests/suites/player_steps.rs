use super::fixture::{db_path, seal, Mock};
use g2a_companion_core::{agent::Agent, memory::Memory};
use serde_json::{json, Value};
mod estimate;

fn trial(turn: u64, water: i64, clicked: Option<&str>) -> Value {
    json!({"id":"00-01","turn":turn,"status":"playing","remaining":20-turn,
        "objective":"给储罐补水。","legal":["进水","等待"],
        "state":{"水":water,"_PRIVATE":turn},
        "player_step":{"turn":turn,"choice":clicked}})
}

fn set(h: &Mock, t: Value) {
    let mut d = h.0.borrow_mut();
    d.view["rev"] = json!(d.view["rev"].as_u64().unwrap() + 1);
    d.view["state_brief"]["trial"] = t;
}

fn session(h: Mock, run: impl FnOnce(&Mock, &mut Agent<Mock>)) {
    let path = db_path();
    let mut a = Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None)
        .local_policy(false, false);
    a.command(&json!({"op":"open"})).unwrap();
    run(&h, &mut a);
    assert!(!path.exists());
    assert!(h.0.borrow().calls.iter().all(|(op, _)| matches!(
        op.as_str(),
        "session.authorize" | "session.heartbeat" | "context.pull" | "session.close"
    )));
}

fn watch(a: &mut Agent<Mock>) -> Value {
    let view = a.command(&json!({"op":"observe"})).unwrap();
    assert!(!view.to_string().contains("PRIVATE"));
    view
}

fn ask(a: &mut Agent<Mock>) -> Value {
    let view = a.command(&json!({"op":"ask_next"})).unwrap();
    assert!(view.get("ticket").is_none() && !view.to_string().contains("PRIVATE"));
    view
}

#[test]
fn stable_mixed_and_evicted_whole_turn_deltas_are_grouped_by_button() {
    session(Mock::default(), |h, a| {
        set(h, trial(0, 2, None));
        assert!(watch(a).get("observed_change").is_none());
        for (i, key, water, expected) in [
            (1, "进水", 3, "1 次「进水」，净变化：水 +1"),
            (2, "等待", 1, "1 次「等待」，净变化：水 -2"),
            (3, "进水", 2, "2 次「进水」，每次净变化：水 +1"),
            (4, "进水", 2, "3 次「进水」，各次公开读数的净变化不一致"),
        ] {
            set(h, trial(i, water, Some(key)));
            let query = ask(a);
            assert_eq!(ask(a), query);
            let answer = watch(a);
            assert_eq!(query["observed_change"], answer["observed_change"]);
            let text = answer["observed_change"].as_str().unwrap();
            assert!(
                text.contains(expected) && text.contains("环境影响"),
                "{text}"
            );
            let again = watch(a);
            assert_eq!(again["delta"], "unchanged");
            assert_eq!(again["observed_change"], answer["observed_change"]);
            assert_eq!(again["suggestion"], answer["suggestion"]);
            set(h, trial(i, water, Some(key))); // lease-only refresh
            assert_eq!(watch(a)["observed_change"], query["observed_change"]);
        }
        for i in 5..=12 {
            set(h, trial(i, i as i64, Some("进水")));
            watch(a);
        }
        let last = ask(a);
        assert!(last["observed_change"].as_str().unwrap().contains("8 次"));
        set(h, trial(13, 13, Some("进水")));
        assert!(watch(a)["observed_change"]
            .as_str()
            .unwrap()
            .contains("每次净变化：水 +1"));
    });
}

#[test]
fn unchanged_menu_fallback_retires_the_offer_but_does_not_invent_an_alternative() {
    session(Mock::default(), |h, a| {
        set(h, trial(0, 2, None));
        watch(a);
        set(h, trial(1, 2, Some("进水")));
        let first = watch(a);
        let ticket = &first["suggestion"]["ticket"];
        assert!(ticket.is_string());
        set(h, trial(2, 2, Some("进水")));
        let q = ask(a);
        assert!(q["choice"].is_null() && q["why"].as_str().unwrap().contains("连续两次"));
        assert_eq!(
            a.command(&json!({"op":"confirm","ticket":ticket})),
            Err("no_suggestion")
        );
        let blocked = watch(a);
        assert!(blocked["suggestion"].is_null());
        assert_eq!(q["why"], blocked["advice_explanation"]);
        set(h, trial(3, 3, Some("进水")));
        assert_eq!(watch(a)["suggestion"]["choice"], "进水");
    });
}

#[test]
fn no_inferred_press_from_asks_skips_unknown_values_or_an_unrelated_menu() {
    session(Mock::default(), |h, a| {
        for i in 0..3 {
            set(h, trial(i, 2, (i != 0).then_some("进水")));
            assert!(ask(a).get("observed_change").is_none());
        }
        assert!(watch(a).get("observed_change").is_none());
        set(h, trial(4, 4, Some("进水")));
        assert!(watch(a).get("observed_change").is_none());
        let mut next = trial(5, 5, Some("整理"));
        next["legal"] = json!(["整理", "进水"]);
        set(h, next);
        assert!(watch(a).get("observed_change").is_none());
    });
    for (field, bad) in [
        ("player_step", Value::Null),
        ("player_step", json!({"turn":1,"choice":null})),
        ("player_step", json!({"turn":0,"choice":"进水"})),
        ("player_step", json!({"turn":1,"choice":"进水","extra":0})),
        ("player_step", json!({"turn":1,"choice":"PRIVATE"})),
        ("remaining", json!(15)),
        ("objective", json!("另一个目标。")),
        ("id", json!("00-02")),
        ("state", json!({"水":null})),
        ("state", json!({"水":4,"温":0})),
        ("state", json!({"水":3.5})),
        ("state", json!({"_PRIVATE":12})),
    ] {
        session(Mock::default(), |h, a| {
            set(h, trial(0, 2, None));
            watch(a);
            let mut t = trial(1, 3, Some("进水"));
            t[field] = bad;
            set(h, t);
            assert!(watch(a).get("observed_change").is_none(), "{field}");
        });
    }
}

#[test]
fn authorization_epoch_and_observation_errors_break_the_chain() {
    for event in [
        "offline", "revoked", "epoch", "invalid", "staged", "no_chat",
    ] {
        let h = Mock::default();
        if event == "no_chat" {
            let mut d = h.0.borrow_mut();
            d.auth["frozen_scope"]["allow_chat"] = json!(false);
            seal(&mut d.auth);
        }
        session(h, |h, a| {
            set(h, trial(0, 2, None));
            watch(a);
            match event {
                "offline" | "revoked" => {
                    h.0.borrow_mut().mode = event;
                    assert!(a.command(&json!({"op":"observe"})).is_err());
                    h.0.borrow_mut().mode = "success";
                    if event == "revoked" {
                        a.command(&json!({"op":"open"})).unwrap();
                    }
                }
                "epoch" => h.0.borrow_mut().view["epoch"] = json!(2),
                "invalid" => {
                    h.0.borrow_mut().view["state_brief"]["trial"]["legal"] = Value::Null;
                    assert_eq!(a.command(&json!({"op":"observe"})), Err("invalid_mask"));
                }
                "staged" => h.0.borrow_mut().view["active_methods"] = json!([]),
                _ => {}
            }
            set(h, trial(1, 3, Some("进水")));
            assert!(watch(a).get("observed_change").is_none(), "{event}");
        });
    }
}

#[test]
fn step_replacement_invalidates_ticket_and_history_cannot_overrule_preview() {
    session(Mock::default(), |h, a| {
        set(h, trial(0, 2, None));
        watch(a);
        set(h, trial(1, 2, Some("进水")));
        let card = watch(a)["suggestion"].clone();
        h.0.borrow_mut().view["state_brief"]["trial"]["player_step"]["choice"] = json!("等待");
        assert_eq!(
            a.command(&json!({"op":"confirm","ticket":card["ticket"]})),
            Err("stale_context")
        );
        let changed = watch(a);
        assert!(changed.get("observed_change").is_none());
    });
    session(Mock::default(), |h, a| {
        set(h, trial(0, 2, None));
        watch(a);
        set(h, trial(1, 2, Some("进水")));
        watch(a);
        let mut t = trial(2, 2, Some("进水"));
        t["visible_effects"] = json!({"kind":"gauge_caps_v1","for_turn":2,
            "checks":[{"gauge":"水","start":2,"max":3,"phase":"action"}],
            "changes":[{"choice":"进水","gauge":"水","phase":"action","delta":1}]});
        set(h, t.clone());
        assert_eq!(watch(a)["suggestion"]["choice"], "进水");
        t["visible_effects"]["changes"][0]["delta"] = json!(2);
        set(h, t);
        let v = watch(a);
        assert!(
            v["suggestion"].is_null()
                && v["advice_explanation"]
                    .as_str()
                    .unwrap()
                    .contains("超过上限")
        );
        assert!(v.get("observed_change").is_none());
    });
}

#[test]
fn repeated_delta_cannot_unlock_a_recipe_and_a_sole_option_is_not_a_menu_guess() {
    session(Mock::default(), |h, a| {
        for i in 0..=2 {
            let mut t = trial(i, i as i64, (i != 0).then_some("底液"));
            t["objective"] = json!("染料浓度是色素与水的比例，订单需要两份水配四份色素。");
            t["state"] = json!({"水":i,"色素":0,"封缸":0});
            t["legal"] = json!(["底液", "浓浆", "封缸"]);
            set(h, t);
            assert!(watch(a)["suggestion"].is_null());
        }
        let q = ask(a);
        assert!(q["choice"].is_null() && q["why"].as_str().unwrap().contains("配料"));
        assert!(q["observed_change"]
            .as_str()
            .unwrap()
            .contains("每次净变化：水 +1"));
    });
    session(Mock::default(), |h, a| {
        for i in 0..=2 {
            let mut t = trial(i, 2, (i != 0).then_some("等待"));
            t["legal"] = json!(["等待"]);
            set(h, t);
            assert_eq!(watch(a)["suggestion"]["choice"], "等待");
        }
    });
}
