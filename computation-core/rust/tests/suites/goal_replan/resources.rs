use super::{compare, observe, run, set, Value};
use serde_json::json;

const RULE: &str = "多表目标：产=3至4，温=0至4，电=0至1。按键效果：快（产+2，温+2，电-1）；稳（电-1，产+1，温+0）；等（温+0，电+0，产+0）。拍末限制：第2拍温=0。读数不得为负。";

fn trial(turn: u64, remaining: u64, key: Option<&str>, rule: &str) -> Value {
    json!({"turn":turn,"status":"playing","remaining":remaining,"id":"00-20",
        "objective":rule,"legal":["等","稳","快"],"state":{"产":0,"温":0,"电":3,"_PRIVATE":7},
        "player_step":{"turn":turn,"choice":key}})
}

#[test]
fn absolute_limits_include_the_winning_turn_and_expire_even_on_a_late_join() {
    for (limits, turn, left, expected, cost) in [
        ("第2拍温=0至4", 0, 2, Some("快"), 2),
        ("第2拍温=0至2", 0, 2, Some("快"), 2),
        ("第2拍温=0", 0, 2, None, 0),
        ("第2拍温=0", 0, 3, Some("稳"), 3),
        ("第2拍温=0", 1, 2, Some("稳"), 2),
        ("第2拍温=0", 2, 2, Some("快"), 2),
        ("第3拍温=0", 0, 2, Some("快"), 2),
        ("第2拍温=0；第2拍电=1；第3拍温=2", 0, 3, Some("稳"), 3),
        ("第2拍温=0；第2拍电=1；第3拍温=1", 0, 3, None, 0),
        ("第1至3拍电=3", 1, 4, Some("等"), 4),
        ("第1至3拍电=3", 1, 3, None, 0),
        ("第1至12拍电=3", 0, 20, None, 0),
    ] {
        run(|h, a| {
            let rule = RULE.replace("第2拍温=0", limits);
            set(h, trial(turn, left, None, &rule));
            let v = compare(a, expected);
            if expected.is_some() {
                assert_eq!(v["suggestion"]["reason"], "public_declared_plan");
                assert!(v["suggestion"]["explanation"]
                    .as_str()
                    .unwrap()
                    .contains(&format!("{cost} 拍的走法")));
            } else {
                assert!(v["advice_explanation"]
                    .as_str()
                    .unwrap()
                    .contains("完整路线"));
            }
            assert!(v["observed_change"].is_null());
            assert!(!v.to_string().contains("PRIVATE"));
        });
    }
}

#[test]
fn four_named_coordinates_are_matched_by_name_and_goal_bands_are_closed() {
    let four = RULE
        .replace("电=0至1", "电=0至1，印=2")
        .replace("快（", "快（印+0，")
        .replace("稳（电-1", "稳（电-1，印+1")
        .replace("等（温+0", "等（温+0，印+0")
        .replace("。拍末限制：第2拍温=0", "");
    run(|h, a| {
        let mut t = trial(0, 3, None, &four);
        t["state"]["印"] = json!(0);
        set(h, t);
        compare(a, Some("快"));
        let mut t = trial(1, 2, Some("快"), &four);
        t["state"] = json!({"印":0,"电":2,"产":2,"温":2});
        set(h, t);
        let v = compare(a, Some("稳"));
        assert!(v["observed_change"]
            .as_str()
            .unwrap()
            .contains("从 7 变为 4"));
    });
    for (turn, state, why) in [
        (3, json!({"产":3,"温":0,"电":0}), "等游戏确认"),
        (3, json!({"产":4,"温":4,"电":1}), "等游戏确认"),
        (3, json!({"产":5,"温":4,"电":1}), "完整路线"),
        (2, json!({"产":3,"温":2,"电":0}), "冲突"),
        (2, json!({"产":1,"温":1,"电":2}), "冲突"),
    ] {
        run(|h, a| {
            let mut t = trial(turn, 3, None, RULE);
            t["state"] = state;
            set(h, t);
            let held = compare(a, None);
            assert!(held["advice_explanation"].as_str().unwrap().contains(why));
        });
    }
}

#[test]
fn only_real_wait_buttons_can_cross_a_window_and_they_are_not_stalls() {
    let rule = RULE.replace("第2拍温=0", "第1至3拍电=3");
    run(|h, a| {
        for i in 0..=3 {
            set(h, trial(i, 5 - i, (i > 0).then_some("等"), &rule));
            let v = compare(a, Some(if i == 3 { "快" } else { "等" }));
            assert_eq!(v["suggestion"]["reason"], "public_declared_plan");
            assert_eq!(observe(a)["suggestion"], v["suggestion"]);
            if i > 0 {
                assert!(v["observed_change"]
                    .as_str()
                    .unwrap()
                    .contains("从 5 变为 5"));
            }
        }
    });
    for menu in [
        json!(["快", "稳"]),
        json!(["等", "稳"]),
        json!(["等", "未声明"]),
    ] {
        run(|h, a| {
            let mut t = trial(0, 5, None, &rule);
            t["legal"] = menu;
            set(h, t);
            compare(a, None);
        });
    }
}

#[test]
fn detours_recheck_the_whole_suffix_including_later_limits() {
    for (limit, expected) in [("第4拍温=0", None), ("第4拍温=0至2", Some("快"))] {
        let rule = RULE.replace("第2拍温=0", limit);
        run(|h, a| {
            for i in 0..=2 {
                set(h, trial(i, 5 - i, (i > 0).then_some("稳"), &rule));
                if i < 2 {
                    compare(a, Some("快"));
                }
            }
            let v = compare(a, expected);
            if expected.is_some() {
                // Both quick presses are needed, but the second must wait until turn 5.
                assert_eq!(v["suggestion"]["reason"], "public_goal_detour");
                assert!(v["suggestion"]["explanation"]
                    .as_str()
                    .unwrap()
                    .contains("3 拍的走法"));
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
fn replacing_a_window_retires_the_ticket_and_history_even_if_readings_match() {
    let wide = RULE.replace("第2拍温=0", "第2拍温=0至2");
    run(|h, a| {
        set(h, trial(0, 3, None, &wide));
        let v = compare(a, Some("快"));
        h.0.borrow_mut().view["state_brief"]["trial"]["objective"] = json!(RULE);
        let confirm = json!({"op":"confirm","ticket":v["suggestion"]["ticket"]});
        assert_eq!(a.command(&confirm), Err("stale_context"));
        assert_eq!(a.command(&confirm), Err("no_suggestion"));
        set(h, trial(0, 3, None, RULE));
        compare(a, Some("稳"));
        set(h, trial(1, 2, Some("稳"), &wide));
        let now = compare(a, Some("快"));
        assert!(now["observed_change"].is_null());
        set(h, trial(1, 1, Some("稳"), RULE));
        compare(a, None);
        assert_eq!(
            a.command(&json!({"op":"confirm","ticket":now["suggestion"]["ticket"]})),
            Err("no_suggestion")
        );
        assert!(h
            .0
            .borrow()
            .calls
            .iter()
            .all(|(op, _)| op != "queue.submit"));
    });
}

#[test]
fn malformed_limits_dimensions_or_vectors_never_fall_back_to_the_menu() {
    for rule in [
        RULE.replace("3至4", "4至3"), RULE.replace("3至4", "3至1000"),
        RULE.replace("3至4", "03至4"), RULE.replace("3至4", "3至4至5"),
        RULE.replace("电=0至1", "产=0至1"), RULE.replace("电-1，产", "电-1，电+0，产"),
        RULE.replace("电-1，产", "产"), RULE.replace("电+0", "电-0"),
        RULE.replace("温+2", "额+2"), RULE.replace("电=0至1", "_PRIVATE=7"),
        RULE.replace("第2拍温=0", "第2拍温=0；第1至2拍温=0"),
        RULE.replace("第2拍温=0", "第2拍温=2至1"), RULE.replace("第2拍", "第0拍"),
        RULE.replace("第2拍", "第02拍"), RULE.replace("第2拍", "第3至2拍"),
        RULE.replace("第2拍", "第1000拍"), RULE.replace("第2拍温", "第2拍未知"),
        RULE.replace("第2拍温=0", "第2拍温=0；第3拍温=0；第4拍温=0；第5拍温=0；第6拍温=0；第7拍温=0；第8拍温=0；第9拍温=0；第10拍温=0"),
        RULE.replace("第2拍温=0", ""), RULE.replace("多表", "双表"),
        format!("假设：{RULE}"),format!("{RULE}除非下雨。"),
    ] {
        run(|h, a| {
            set(h, trial(0, 3, None, &rule));
            let v = compare(a, None);
            assert!(v["advice_explanation"].as_str().unwrap().contains("不完整"), "{rule}");
            assert!(v["observed_change"].is_null() && !v.to_string().contains("PRIVATE"));
        });
    }
}

#[test]
fn preview_or_missing_permission_is_not_an_invitation_to_guess() {
    run(|h, a| {
        let mut t = trial(0, 3, None, RULE);
        t["visible_effects"] = Value::Null;
        set(h, t);
        let v = compare(a, None);
        assert!(v["advice_explanation"].as_str().unwrap().contains("预览"));
        h.0.borrow_mut().view["active_methods"] = json!([]);
        set(h, trial(0, 3, None, RULE));
        assert!(observe(a)["suggestion"].is_null());
    });
}
