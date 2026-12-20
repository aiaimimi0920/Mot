use super::super::{Agent, Mock};
use super::{compare, observe, run, set, trial, Value, RULE};
use serde_json::json;

fn two_stalls(h: &Mock, a: &mut Agent<Mock>, rule: &str, menu: Value) -> Value {
    for turn in 0..=2 {
        let mut t = trial(turn, 5, (turn != 0).then_some("乙"), 0, 0);
        t["objective"] = json!(rule);
        t["legal"] = menu.clone();
        set(h, t);
        if turn < 2 {
            assert_eq!(
                compare(a, Some("乙"))["suggestion"]["reason"],
                "public_declared_plan"
            );
        }
    }
    observe(a)
}

#[test]
fn retry_is_conditional_on_an_independent_exit_and_not_a_detour() {
    // At 2/1, finishing without 乙 needs both 甲 and 丙. The shorter
    // hypothetical route 乙、乙 is not by itself a reason to press again.
    for menu in [json!(["乙"]), json!(["甲", "乙"]), json!(["丙", "乙"])] {
        run(|h, a| {
            let v = two_stalls(h, a, RULE, menu);
            assert!(v["suggestion"].is_null());
            assert!(compare(a, None)["advice_explanation"]
                .as_str()
                .unwrap()
                .contains("替代路线"));
        });
    }
    run(|h, a| {
        let rule = RULE.replace("双表目标", "多表目标");
        let v = two_stalls(h, a, &rule, json!(["丙", "乙", "甲"]));
        assert!(v["suggestion"].is_null());
    });
}

#[test]
fn a_probe_rechecks_the_settlement_and_does_not_commit_its_tail() {
    for changed in [false, true] {
        run(|h, a| {
            let v = two_stalls(h, a, RULE, json!(["丙", "乙", "甲"]));
            let card = &v["suggestion"];
            assert_eq!(card["reason"], "public_goal_retry");
            assert!(card["explanation"]
                .as_str()
                .unwrap()
                .contains("若读数仍不变就停"));
            assert!(v["observed_change"].as_str().unwrap().contains("连续两次"));
            assert_eq!(compare(a, Some("乙"))["suggestion"], *card);
            let (x, y) = if changed { (2, 1) } else { (0, 0) };
            set(h, trial(3, 5, Some("乙"), x, y));
            let next = compare(a, changed.then_some("乙"));
            if changed {
                assert_eq!(next["suggestion"]["reason"], "public_declared_plan");
            } else {
                assert!(next["advice_explanation"]
                    .as_str()
                    .unwrap()
                    .contains("暂时避开"));
            }
            assert!(h
                .0
                .borrow()
                .calls
                .iter()
                .all(|(op, _)| op != "queue.submit"));
        });
    }
}

#[test]
fn a_third_miss_stops_even_with_plenty_of_time_and_an_interleaved_idle_key() {
    run(|h, a| {
        let rule = RULE.replace("风=4，潮=2", "风=2，潮=1");
        for (i, button) in [
            None,
            Some("乙"),
            Some("乙"),
            Some("乙"),
            Some("等"),
            Some("乙"),
            Some("乙"),
        ]
        .into_iter()
        .enumerate()
        {
            let mut t = trial(i as u64, 10, button, 0, 0);
            t["objective"] = json!(rule);
            t["legal"] = json!(["乙", "等"]);
            set(h, t);
            let v = compare(a, (i <= 2).then_some("乙"));
            if i == 2 {
                assert_eq!(v["suggestion"]["reason"], "public_goal_retry");
            }
        }
    });
}

#[test]
fn a_full_unchanged_window_cannot_prove_the_retry_is_unused() {
    run(|h, a| {
        let rule = RULE.replace("风=4，潮=2", "风=2，潮=1");
        for i in 0..=11 {
            let key = match i {
                0 => None,
                4..=9 => Some("等"),
                _ => Some("乙"),
            };
            let mut t = trial(i, 15, key, 0, 0);
            t["objective"] = json!(rule);
            t["legal"] = json!(["乙", "等"]);
            set(h, t);
            let v = observe(a);
            if i == 2 {
                assert_eq!(v["suggestion"]["reason"], "public_goal_retry");
            } else if i == 11 {
                assert!(v["suggestion"].is_null());
            }
        }
    });
}

#[test]
fn retry_ticket_requires_the_original_evidence_and_current_permission() {
    for action in ["confirm", "decline", "evidence", "menu", "grant"] {
        run(|h, a| {
            let v = two_stalls(h, a, RULE, json!(["丙", "乙", "甲"]));
            let ticket = &v["suggestion"]["ticket"];
            let confirm = json!({"op":"confirm","ticket":ticket});
            match action {
                "confirm" => assert_eq!(a.command(&confirm).unwrap()["queue_state"], "completed"),
                "decline" => {
                    a.command(&json!({"op":"decline","ticket":ticket})).unwrap();
                    assert!(observe(a)["suggestion"].is_null());
                }
                _ => {
                    if action == "evidence" {
                        let rev = h.0.borrow().view["rev"].clone();
                        h.0.borrow_mut().view["rev"] = json!(1);
                        assert_eq!(a.command(&json!({"op":"observe"})), Err("stale_context"));
                        h.0.borrow_mut().view["rev"] = rev;
                    } else if action == "menu" {
                        h.0.borrow_mut().view["state_brief"]["trial"]["legal"] =
                            json!(["乙", "甲"]);
                    } else {
                        h.0.borrow_mut().view["active_methods"] = json!([]);
                    }
                    assert_eq!(a.command(&confirm), Err("stale_context"));
                }
            }
            assert_eq!(a.command(&confirm), Err("no_suggestion"));
            let d = h.0.borrow();
            let sent: Vec<_> = d
                .calls
                .iter()
                .filter(|(op, _)| op == "queue.submit")
                .collect();
            assert_eq!(sent.len(), usize::from(action == "confirm"));
            if action == "confirm" {
                assert_eq!(
                    sent[0].1["steps"],
                    json!([{"step_index":0,"method_id":"#40","actor":"player","args":{"choice":"乙"}}])
                );
            }
        });
    }
}
