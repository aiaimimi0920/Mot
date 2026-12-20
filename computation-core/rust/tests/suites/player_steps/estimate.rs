use super::{ask, session, set, trial, watch, Agent, Mock, Value};
use serde_json::json;
mod ranking;
mod relearn;
mod review;

const ORDER: &str = "染料浓度是色素与水的比例，订单需要五份水配八份色素。";
const PLATFORM: &str = "起跳时蓄力决定落点，三至四为平台，落空结束。";

fn mix(turn: u64, water: i64, pigment: i64, key: Option<&str>) -> Value {
    let mut t = trial(turn, water, key);
    t["objective"] = json!(ORDER);
    t["remaining"] = json!(9 - turn);
    t["legal"] = json!(["浓浆", "底液", "封缸"]);
    t["state"] = json!({"水":water,"色素":pigment,"封缸":0,"_PRIVATE":turn});
    t
}

fn jump(turn: u64, force: i64) -> Value {
    let mut t = trial(turn, force, (turn != 0).then_some("微调"));
    t["objective"] = json!(PLATFORM);
    t["remaining"] = json!(4 - turn);
    t["legal"] = json!(["起跳", "蓄力", "微调"]);
    t["state"] = json!({"力":force,"腾空":0,"落点":0,"落空":0});
    t
}

// A local conditional estimate can refine the explanation, never the action.
fn held(a: &mut Agent<Mock>) -> String {
    let reply = ask(a);
    assert_eq!(ask(a), reply);
    let v = watch(a);
    assert!(
        reply["choice"].is_null() && v["suggestion"].is_null(),
        "{v}"
    );
    assert_eq!(reply["why"], v["advice_explanation"]);
    assert_eq!(reply["observed_change"], v["observed_change"]);
    assert!(!v["chat_delivered"].as_bool().unwrap());
    v["observed_change"].as_str().unwrap_or_default().into()
}

#[test]
fn two_independent_vectors_predict_the_next_reading_then_a_changed_environment_retracts_it() {
    session(Mock::default(), |h, a| {
        for (i, w, p, k) in [
            (0, 0, 0, None),
            (1, 1, 1, Some("底液")),
            (2, 2, 2, Some("底液")),
            (3, 2, 3, Some("浓浆")),
        ] {
            set(h, mix(i, w, p, k));
            assert!(!held(a).contains("预计"));
        }
        set(h, mix(4, 2, 4, Some("浓浆")));
        let note = held(a);
        assert!(
            note.contains("「底液」2 次") && note.contains("预计为水 3、色素 5"),
            "{note}"
        );
        assert!(note.contains("4 拍调整，另留 1 拍「封缸」"));
        assert_eq!(held(a), note);
        assert_eq!(
            a.command(&json!({"op":"confirm","ticket":"not-an-offer"})),
            Err("no_suggestion")
        );

        set(h, mix(5, 3, 6, Some("底液")));
        let note = held(a);
        assert!(
            note.contains("推算应为水 3、色素 5，实际为水 3、色素 6"),
            "{note}"
        );
        assert!(note.contains("已停止"));
        set(h, mix(6, 4, 7, Some("底液")));
        assert!(!held(a).contains("预计"));
        set(h, mix(7, 5, 8, Some("底液")));
        assert_eq!(ask(a)["choice"], "封缸");
        assert_eq!(watch(a)["suggestion"]["reason"], "public_finish");
    });
}

#[test]
fn signed_force_projection_reserves_jump_and_only_measured_force_allows_it() {
    for (from, step, expected) in [(0, 1, "力度 3"), (7, -1, "力度 4")] {
        session(Mock::default(), |h, a| {
            for i in 0..=2 {
                set(h, jump(i, from + step * i as i64));
                let note = held(a);
                assert_eq!(note.contains("预计"), i == 2, "{note}");
                if i == 2 {
                    assert!(note.contains(expected) && note.contains("另留 1 拍「起跳」"));
                }
            }
            let mut arrived = jump(3, from + 3 * step);
            arrived["legal"] = json!(["微调", "蓄力", "起跳"]);
            set(h, arrived.clone());
            assert_eq!(ask(a)["choice"], "起跳");
            let v = watch(a);
            assert_eq!(v["suggestion"]["choice"], "起跳");
            assert_eq!(v["suggestion"]["reason"], "public_finish");
            arrived["state"]["腾空"] = json!(1);
            set(h, arrived);
            assert!(watch(a)["suggestion"].is_null());
        });
    }
}

#[test]
fn charge_only_is_not_a_license_to_repeat_or_jump_on_bad_evidence() {
    for increment in [0, 1] {
        session(Mock::default(), |h, a| {
            for i in 0..=2 {
                let mut t = jump(i, i as i64 * increment);
                t["legal"] = json!(["起跳", "蓄力"]);
                t["player_step"]["choice"] = json!((i > 0).then_some("蓄力"));
                set(h, t);
                if i == 0 {
                    assert_eq!(watch(a)["suggestion"]["choice"], "蓄力");
                } else {
                    assert_eq!(held(a).contains("预计为力度 3"), increment == 1 && i == 2);
                }
            }
        });
    }
    for range in ["五至三", "三至十", "三至四但有陷阱"] {
        session(Mock::default(), |h, a| {
            let mut t = jump(0, 3);
            t["objective"] = json!(PLATFORM.replace("三至四", range));
            set(h, t);
            assert!(ask(a)["choice"].is_null());
            assert!(watch(a)["suggestion"].is_null());
        });
    }
}

#[test]
fn insufficient_budget_unavailable_finish_overshoot_and_unknown_gauges_never_project() {
    for case in [
        "last",
        "no_finish",
        "overshoot",
        "extra",
        "zero",
        "wrong_direction",
        "changed_target",
    ] {
        session(Mock::default(), |h, a| {
            for i in 0..=2 {
                let mut t = jump(i, i as i64);
                match case {
                    "last" => t["remaining"] = json!(3 - i),
                    "no_finish" => t["legal"] = json!(["蓄力", "微调"]),
                    "overshoot" => {
                        t["objective"] = json!(PLATFORM.replace("三至四", "五至五"));
                        t["state"]["力"] = json!(2 * i);
                    }
                    "extra" => t["state"]["风"] = json!(0),
                    "zero" => t["state"]["力"] = json!(2),
                    "wrong_direction" => t["state"]["力"] = json!(5 + i),
                    _ => t["objective"] = json!(PLATFORM.replace("三至四", "五至六")),
                }
                set(h, t);
                assert!(!held(a).contains("预计"), "{case}");
            }
        });
    }
}

#[test]
fn a_preview_even_on_a_previous_frame_or_a_menu_change_breaks_the_estimation_window() {
    for case in [
        "menu",
        "invalid_preview",
        "preview",
        "epoch",
        "skip_observe",
    ] {
        session(Mock::default(), |h, a| {
            for i in 0..=2 {
                let mut t = jump(i, i as i64);
                if i == 1 {
                    match case {
                        "menu" => t["legal"] = json!(["微调", "起跳", "蓄力"]),
                        "invalid_preview" => t["visible_effects"] = Value::Null,
                        "preview" => {
                            t["visible_effects"] = json!({"kind":"gauge_caps_v1","for_turn":1,
                            "checks":[{"gauge":"力","start":1,"max":4,"phase":"action"}],
                            "changes":[{"choice":"微调","gauge":"力","phase":"action","delta":1}]})
                        }
                        "epoch" => h.0.borrow_mut().view["epoch"] = json!(2),
                        _ => {}
                    }
                }
                set(h, t);
                if case == "skip_observe" && i == 1 {
                    assert!(ask(a)["choice"].is_null());
                    continue;
                }
                assert!(!held(a).contains("预计"), "{case}");
            }
        });
    }
}

#[test]
fn same_public_position_projects_different_first_actions_when_measured_doses_are_swapped() {
    for (water_key, other) in [("底液", "浓浆"), ("浓浆", "底液")] {
        session(Mock::default(), |h, a| {
            for (i, w, p, key) in [
                (0, 0, 0, None),
                (1, 1, 1, Some(water_key)),
                (2, 1, 2, Some(other)),
                (3, 2, 3, Some(water_key)),
                (4, 2, 4, Some(other)),
            ] {
                let mut t = mix(i, w, p, key);
                t["objective"] = json!(ORDER.replace("八份", "七份"));
                set(h, t);
                let note = held(a);
                if i == 4 {
                    assert!(note.contains(&format!("以「{water_key}」开头")), "{note}");
                    assert!(note.contains("预计为水 3、色素 5") && note.contains("3 拍调整"));
                }
            }
        });
    }
}
