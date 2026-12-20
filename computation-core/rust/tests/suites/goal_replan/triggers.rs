use super::{compare, observe, run, set, Value};
use serde_json::json;

const RULE: &str = "多表目标：产=3至4，温=0至2，电=0至1。按键效果：快（产+2，温+2，电-1）；稳（产+1，温+0，电-1）。按键前提：快（温=0，电=1至3）；稳（电=1至3，温=0至4）。按后依次触发：温=3至9，电=0至2时（温-2，产-1，电+0）。拍末限制：第1拍温=0至2。读数不得为负。";

fn trial(turn: u64, remaining: u64, key: Option<&str>, rule: &str) -> Value {
    json!({"turn":turn,"status":"playing","remaining":remaining,"id":"00-21",
        "objective":rule,"legal":["稳","快"],"state":{"产":0,"温":0,"电":3,"_PRIVATE":4},
        "player_step":{"turn":turn,"choice":key}})
}

#[test]
fn each_transition_checks_its_own_preconditions_and_first_step_forecast() {
    for (rule, expected, after) in [
        (RULE.to_owned(), Some("快"), "产=2，温=2，电=2"),
        (
            RULE.replace("温=0至4", "温=0"),
            Some("稳"),
            "产=1，温=0，电=2",
        ),
        (RULE.replace("温=3至9", "温=2至9"), None, ""),
        (RULE.replace("电=1至3", "电=1至2"), None, ""),
        (RULE.replace("电=1至3", "电=3"), None, ""),
    ] {
        run(|h, a| {
            set(h, trial(0, 2, None, &rule));
            let v = compare(a, expected);
            if expected.is_some() {
                let why = v["suggestion"]["explanation"].as_str().unwrap();
                assert!(why.contains("2 拍的走法") && why.contains(after), "{why}");
                assert!(why.contains("触发 0 项事件"));
                assert_eq!(v["suggestion"], observe(a)["suggestion"]);
            } else {
                assert!(v["advice_explanation"]
                    .as_str()
                    .unwrap()
                    .contains("完整路线"));
            }
            assert!(v["observed_change"].is_null() && !v.to_string().contains("PRIVATE"));
        });
    }
}

#[test]
fn unannounced_change_uses_actual_panel_and_cannot_reuse_the_first_ticket() {
    for left in [1, 2] {
        run(|h, a| {
            set(h, trial(0, left + 1, None, RULE));
            let card = compare(a, Some("快"));
            let mut next = trial(1, left, Some("快"), RULE);
            // The public heat stayed at zero, not the forecast of two.
            next["state"] = json!({"产":1,"温":0,"电":3});
            set(h, next);
            let revised = compare(a, (left == 2).then_some("快"));
            assert!(revised["observed_change"]
                .as_str()
                .unwrap()
                .contains("从 5 变为 4"));
            if left == 2 {
                assert!(revised["suggestion"]["explanation"]
                    .as_str()
                    .unwrap()
                    .contains("产=3，温=2，电=2"));
            }
            let old = json!({"op":"confirm","ticket":card["suggestion"]["ticket"]});
            assert_eq!(
                a.command(&old),
                Err(if left == 1 {
                    "no_suggestion"
                } else {
                    "invalid_confirmation"
                })
            );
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
fn same_revision_event_change_removes_the_offer_and_never_acts_on_a_locked_suffix() {
    for rule in [
        RULE.replace("温=3至9", "温=2至9"),
        RULE.replace("温=0至4", "温=0"),
    ] {
        run(|h, a| {
            set(h, trial(0, 2, None, RULE));
            let v = compare(a, Some("快"));
            h.0.borrow_mut().view["state_brief"]["trial"]["objective"] = json!(rule);
            let confirm = json!({"op":"confirm","ticket":v["suggestion"]["ticket"]});
            assert_eq!(a.command(&confirm), Err("stale_context"));
            assert_eq!(a.command(&confirm), Err("no_suggestion"));
            assert!(h
                .0
                .borrow()
                .calls
                .iter()
                .all(|(op, _)| op != "queue.submit"));
        });
    }
    run(|h, a| {
        let mut t = trial(0, 2, None, RULE);
        t["legal"] = json!(["快"]);
        set(h, t);
        compare(a, None);
        let mut t = trial(0, 2, None, RULE);
        t["visible_effects"] = Value::Null;
        set(h, t);
        let v = compare(a, None);
        assert!(v["advice_explanation"].as_str().unwrap().contains("预览"));
        h.0.borrow_mut().view["active_methods"] = json!([]);
        set(h, trial(0, 2, None, RULE));
        assert!(observe(a)["suggestion"].is_null());
    });
}

#[test]
fn every_event_runs_once_in_order_before_limits_and_goal_even_after_a_noop() {
    let rule = "多表目标：量=2，标=0。按键效果：候（量+0，标+0）。按后依次触发：标=0时（量+1，标+1）；标=1时（标-1，量+0）。拍末限制：第1拍标=0。读数不得为负。";
    for (rule, expected) in [
        (rule.to_owned(), Some("候")),
        (
            rule.replace(
                "标=0时（量+1，标+1）；标=1时（标-1，量+0）",
                "标=1时（标-1，量+0）；标=0时（量+1，标+1）",
            ),
            None,
        ),
        (rule.replace("量=2，标=0", "量=1，标=1"), None),
        (
            rule.replace("量+1，标+1", "量+1，标-1")
                .replace("标=1时（标-1", "标=0时（标+1"),
            None,
        ),
    ] {
        run(|h, a| {
            let mut t = trial(0, 2, None, &rule);
            t["legal"] = json!(["候"]);
            t["state"] = json!({"量":0,"标":0});
            set(h, t);
            let v = compare(a, expected);
            if expected.is_some() {
                let why = v["suggestion"]["explanation"].as_str().unwrap();
                assert!(
                    why.contains("2 拍的走法")
                        && why.contains("触发 2 项事件")
                        && why.contains("量=1，标=0")
                );
            }
        });
    }
}

#[test]
fn planned_counter_effects_can_wait_but_unexpected_stalls_need_an_event_safe_detour() {
    let wait = "多表目标：量=1，标=0。按键效果：候（量+1，标+1）；做（量+1，标+0）。按后依次触发：标=1时（量-1，标-1）。拍末限制：第1至3拍量=0。读数不得为负。";
    run(|h, a| {
        for i in 0..=3 {
            let mut t = trial(i, 4 - i, (i > 0).then_some("候"), wait);
            t["state"] = json!({"量":0,"标":0});
            t["legal"] = json!(["做", "候"]);
            set(h, t);
            let v = compare(a, Some(if i == 3 { "做" } else { "候" }));
            assert_eq!(v["suggestion"]["reason"], "public_declared_plan");
        }
    });
    let trap = RULE.replace("温=3至9，电=0至2时（温-2", "产=2，温=0时（温+0");
    for (rule, expected) in [(RULE, Some("稳")), (trap.as_str(), None)] {
        run(|h, a| {
            for i in 0..=2 {
                set(h, trial(i, 5 - i, (i > 0).then_some("快"), rule));
                if i < 2 {
                    compare(a, Some("快"));
                }
            }
            let v = compare(a, expected);
            if expected.is_some() {
                assert_eq!(v["suggestion"]["reason"], "public_goal_detour");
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
                    json!([{"step_index":0,"method_id":"#40","actor":"player","args":{"choice":"稳"}}])
                );
            } else {
                assert!(v["advice_explanation"]
                    .as_str()
                    .unwrap()
                    .contains("替代路线"));
            }
        });
    }
}

#[test]
fn malformed_guard_or_event_is_not_a_partial_plan() {
    for rule in [
        RULE.replace("快（温=0", "慢（温=0"),
        RULE.replace("快（温=0", "快（电=3）；快（温=0"),
        RULE.replace("快（温=0", "快（电=1"),
        RULE.replace("快（温=0，电=1至3）", "快（）"),
        RULE.replace("温=3至9", "温=9至3"),
        RULE.replace("温=3至9", "温=03至9"),
        RULE.replace("电=0至2时", "温=0至2时"),
        RULE.replace("电=0至2时", "_PRIVATE=1时"),
        RULE.replace("温=3至9，电=0至2时", "时"),
        RULE.replace("温-2，产-1", "温-2，温-1"),
        RULE.replace("产-1，电+0", "产-1"),
        RULE.replace("产-1，电+0", "产-1，电-0"),
        RULE.replace(
            "温=3至9",
            &format!("{}温=3至9", "温=2时（温+1，产+1，电+0）；".repeat(8)),
        ),
        RULE.replace("按后依次触发：", "按后依次触发：。按后依次触发："),
        RULE.replace("按键前提：", "按后依次触发："),
        RULE.replace("按后依次触发：", "按键前提："),
        RULE.replace("按后依次触发：", "按后触发："),
        format!("{RULE}仅限晴天。"),
    ] {
        run(|h, a| {
            set(h, trial(0, 4, None, &rule));
            let v = compare(a, None);
            assert!(
                v["advice_explanation"].as_str().unwrap().contains("不完整"),
                "{rule}"
            );
            assert!(v["observed_change"].is_null() && !v.to_string().contains("PRIVATE"));
        });
    }
}
