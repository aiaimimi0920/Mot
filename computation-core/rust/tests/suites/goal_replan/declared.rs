use super::{compare, observe, run, set, Value};
use serde_json::json;
mod retry;

const RULE: &str = "双表目标：风=4，潮=2。按键效果：甲（风+1，潮+1）；乙（潮+1，风+2）；丙（风+1，潮+0）。读数不得为负。";

fn trial(turn: u64, budget: u64, key: Option<&str>, a: i64, b: i64) -> Value {
    json!({"turn":turn,"status":"playing","remaining":budget-turn,"id":"00-19",
        "title":"PRIVATE","objective":RULE,"legal":["丙","乙","甲"],
        "state":{"风":a,"潮":b,"_PRIVATE":42},
        "player_step":{"turn":turn,"choice":key}})
}

#[test]
fn goal_effect_and_permission_are_independent_of_menu_order() {
    for (rule, menu, expected) in [
        (RULE.to_owned(), json!(["甲", "丙", "乙"]), Some("乙")),
        (RULE.to_owned(), json!(["乙", "丙", "甲"]), Some("乙")),
        (
            RULE.replace("风=4", "风=2"),
            json!(["丙", "乙", "甲"]),
            Some("甲"),
        ),
        (
            RULE.replace("甲", "丁").replace("乙", "甲"),
            json!(["丁", "丙", "甲"]),
            Some("甲"),
        ),
        (RULE.to_owned(), json!(["甲", "丙"]), None),
        (
            RULE.replace("潮=2", "潮=0"),
            json!(["乙", "甲", "丙"]),
            None,
        ),
    ] {
        run(|h, a| {
            let mut t = trial(0, 2, None, 0, 0);
            t["objective"] = json!(rule);
            t["legal"] = menu;
            set(h, t);
            let v = compare(a, expected);
            if expected.is_some() {
                assert_eq!(v["suggestion"]["reason"], "public_declared_plan");
                assert!(v["suggestion"]["explanation"]
                    .as_str()
                    .unwrap()
                    .contains("2 拍的走法"));
            } else {
                assert!(v["advice_explanation"]
                    .as_str()
                    .unwrap()
                    .contains("完整路线"));
            }
            assert!(!v.to_string().contains("PRIVATE"));
        });
    }
}

#[test]
fn a_locked_suffix_or_negative_intermediate_reading_is_not_a_route() {
    let rule = "双表目标：风=0，潮=1。按键效果：转（风-2，潮+1）；蓄（风+2，潮+0）。读数不得为负。";
    for (menu, expected) in [
        (json!(["转", "蓄"]), Some("蓄")),
        (json!(["蓄", "无关"]), None),
        (json!(["转"]), None),
    ] {
        run(|h, a| {
            let mut t = trial(0, 2, None, 0, 0);
            t["legal"] = menu;
            t["objective"] = json!(rule);
            set(h, t);
            compare(a, expected);
        });
    }
}

#[test]
fn incomplete_or_qualified_declarations_never_reach_menu_fallback() {
    for rule in [
        format!("不要照做：{RULE}"),
        format!("{RULE}但下一拍规则不同。"),
        RULE.replace("风=4", "潮=4"),
        RULE.replace("风=4", "风=1000"),
        RULE.replace("风=4", "风=04"),
        RULE.replace("风=4", "_PRIVATE=4"),
        RULE.replace("潮+1，风+2", "潮+1，潮+2"),
        RULE.replace("潮+1，风+2", "潮+1，风2"),
        RULE.replace("风+2", "风+999999999999999999999"),
        RULE.replace("丙（", "乙（"),
        RULE.replace("丙（", "丙\n（"),
        RULE.replace("，潮+0", ""),
        RULE.replace("丙（", "一（风+1，潮+0）；二（风+1，潮+0）；三（风+1，潮+0）；四（风+1，潮+0）；五（风+1，潮+0）；六（风+1，潮+0）；丙（"),
    ] {
        run(|h, a| {
            let mut t = trial(0, 2, None, 0, 0);
            t["objective"] = json!(rule);
            t["legal"] = json!(["乙"]);
            set(h, t);
            let v = compare(a, None);
            assert!(v["advice_explanation"].as_str().unwrap().contains("不完整"), "{v}");
            assert!(v["observed_change"].is_null() && !v.to_string().contains("PRIVATE"));
        });
    }
}

#[test]
fn detours_exclude_the_stalled_button_and_a_retry_needs_a_spare_turn() {
    for budget in [4, 6] {
        run(|h, a| {
            set(h, trial(0, budget, None, 0, 0));
            compare(a, Some("乙"));
            set(h, trial(1, budget, Some("乙"), 0, 0));
            let once = compare(a, Some("乙"));
            assert_eq!(observe(a)["suggestion"], once["suggestion"]);
            set(h, trial(2, budget, Some("乙"), 0, 0));
            let v = compare(a, (budget == 6).then_some("甲"));
            if budget == 4 {
                // Two turns require two effective presses; no margin to probe.
                assert!(v["advice_explanation"]
                    .as_str()
                    .unwrap()
                    .contains("替代路线"));
                assert!(h
                    .0
                    .borrow()
                    .calls
                    .iter()
                    .all(|(op, _)| op != "queue.submit"));
                return;
            }
            assert_eq!(v["suggestion"]["reason"], "public_goal_detour");
            assert!(v["suggestion"]["explanation"]
                .as_str()
                .unwrap()
                .contains("4 拍的走法"));
            let confirm = json!({"op":"confirm","ticket":v["suggestion"]["ticket"]});
            assert_eq!(a.command(&confirm).unwrap()["queue_state"], "completed");
            assert_eq!(a.command(&confirm), Err("no_suggestion"));
            let d = h.0.borrow();
            let sent: Vec<_> = d
                .calls
                .iter()
                .filter(|(op, _)| op == "queue.submit")
                .collect();
            assert_eq!(sent.len(), 1);
            assert_eq!(
                sent[0].1["steps"],
                json!([{"step_index":0,"method_id":"#40","actor":"player","args":{"choice":"甲"}}])
            );
        });
    }
}

#[test]
fn stale_declarations_cannot_be_confirmed_and_preview_breaks_the_run() {
    for event in ["target", "effect", "menu", "preview", "grant"] {
        run(|h, a| {
            set(h, trial(0, 2, None, 0, 0));
            let card = compare(a, Some("乙"));
            {
                let mut d = h.0.borrow_mut();
                let t = &mut d.view["state_brief"]["trial"];
                match event {
                    "target" => t["objective"] = json!(RULE.replace("风=4", "风=2")),
                    "effect" => t["objective"] = json!(RULE.replace("风+2", "风+1")),
                    "menu" => t["legal"] = json!(["甲", "丙"]),
                    "preview" => t["visible_effects"] = Value::Null,
                    _ => d.view["active_methods"] = json!([]),
                }
            }
            assert_eq!(
                a.command(&json!({"op":"confirm","ticket":card["suggestion"]["ticket"]})),
                Err("stale_context")
            );
            if event == "grant" {
                // Removing readiness changes the filtered frame. Reusing its
                // old revision must fail even before the next observation.
                assert_eq!(a.command(&json!({"op":"observe"})), Err("stale_context"));
                set(h, trial(0, 2, None, 0, 0));
                assert!(observe(a)["suggestion"].is_null());
            }
            assert!(h
                .0
                .borrow()
                .calls
                .iter()
                .all(|(op, _)| op != "queue.submit"));
        });
    }
    run(|h, a| {
        set(h, trial(0, 7, None, 0, 0));
        compare(a, Some("乙"));
        let mut t = trial(1, 7, Some("乙"), 0, 0);
        t["visible_effects"] = json!({"kind":"gauge_caps_v1","for_turn":1,
            "checks":[{"gauge":"风","start":0,"max":4,"phase":"action"}],
            "changes":[{"choice":"乙","gauge":"风","phase":"action","delta":1}]});
        set(h, t);
        let v = compare(a, None);
        assert!(v["advice_explanation"].as_str().unwrap().contains("预览"));
        set(h, trial(2, 7, Some("乙"), 0, 0));
        let v = compare(a, Some("乙"));
        assert!(v["observed_change"].is_null());
    });
}

#[test]
fn a_button_name_from_another_task_does_not_change_the_model_or_erase_a_stall() {
    run(|h, a| {
        for i in 0..=2 {
            let mut t = trial(i, 6, (i > 0).then_some("联票"), 0, 0);
            t["objective"] = json!(RULE.replace("乙", "联票"));
            t["legal"] = json!(["丙", "联票", "甲"]);
            set(h, t);
            let v = compare(a, Some(if i == 2 { "甲" } else { "联票" }));
            if i == 2 {
                assert_eq!(v["suggestion"]["reason"], "public_goal_detour");
            }
        }
    });
}

#[test]
fn measured_goal_waits_for_game_and_bad_readings_are_not_zero() {
    for (state, reason) in [
        (json!({"风":4,"潮":2}), "等游戏确认"),
        (json!({"风":0}), "不完整"),
        (json!({"风":0,"潮":null}), "不完整"),
        (json!({"风":0,"潮":-1}), "不完整"),
        (json!({"风":0,"潮":0,"开关":0}), "不完整"),
    ] {
        run(|h, a| {
            let mut t = trial(0, 5, None, 0, 0);
            t["state"] = state;
            set(h, t);
            let v = compare(a, None);
            assert!(v["advice_explanation"].as_str().unwrap().contains(reason));
        });
    }
}
