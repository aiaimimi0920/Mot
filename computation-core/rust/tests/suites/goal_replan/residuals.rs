use super::{compare, observe, run, set, Value};
use serde_json::json;

const RULE: &str = "多表目标：产=12，温=0至999，电=0。按键效果：做（温+0，电-1，产+1）；另（产+1，温+0，电-1）。按键前提：做（电=1至12）。按后依次触发：产=1至12时（温+1，产+0，电+0）。读数不得为负。";

fn trial(turn: i64, heat: i64) -> Value {
    json!({"turn":turn,"status":"playing","remaining":12-turn,"id":"00-22",
        "objective":RULE,"legal":["另","做"],"state":{"温":heat,"电":12-turn,"产":turn,"_PRIVATE":42},
        "player_step":{"turn":turn,"choice":(turn>0).then_some("做")}})
}

fn note(v: &Value) -> &str {
    v["observed_change"].as_str().unwrap_or("")
}

#[test]
fn three_actual_transitions_not_polls_and_no_recursive_correction() {
    run(|h, a| {
        for i in 0..=10 {
            let t = trial(i, i * 2);
            set(h, t.clone());
            let v = compare(a, Some("做"));
            let base = format!("结束时产={}，温={}，电={}", i + 1, 2 * i + 1, 11 - i);
            assert!(v["suggestion"]["explanation"]
                .as_str()
                .unwrap()
                .contains(&base));
            assert!(!v["suggestion"].to_string().contains("修正"));
            assert!(!v.to_string().contains("PRIVATE"));
            let corrected = format!("修正估计：产={}，温={}，电={}", i + 1, 2 * i + 2, 11 - i);
            assert_eq!(note(&v).contains(&corrected), i >= 3, "{v}");
            if i >= 3 {
                assert!(note(&v).contains(&format!("连续 {} 次与题面预测相差温+1", i.min(8))));
            }
            assert_eq!(observe(a)["suggestion"], v["suggestion"]);
            set(h, t); // lease refresh with a new revision, same evidence
            assert_eq!(note(&compare(a, Some("做"))), note(&v));
        }
        assert!(h
            .0
            .borrow()
            .calls
            .iter()
            .all(|(op, _)| op != "queue.submit"));
    });
}

#[test]
fn unexpected_offset_is_withdrawn_immediately_then_relearned_from_new_samples() {
    for step in [0, 1, 3] {
        run(|h, a| {
            for i in 0..=7 {
                let heat = if i <= 3 { 2 * i } else { 6 + (i - 3) * step };
                set(h, trial(i, heat));
                let v = compare(a, Some("做"));
                assert_eq!(note(&v).contains("暂停修正"), i == 4);
                assert_eq!(
                    note(&v).contains("修正估计："),
                    i == 3 || (i >= 6 && step != 1)
                );
                if i >= 6 && step != 1 {
                    assert!(note(&v).contains(&format!("温={}，电=", heat + step)));
                }
            }
        });
    }
}

#[test]
fn samples_never_cross_changed_permissions_buttons_rules_or_missing_frames() {
    for event in [
        "button", "menu", "rule", "scene", "step", "preview", "gap", "epoch", "grant",
    ] {
        run(|h, a| {
            for i in 0..=2 {
                set(h, trial(i, 2 * i));
                compare(a, Some("做"));
            }
            let mut t = trial(3, 6);
            match event {
                "button" => t["player_step"]["choice"] = json!("另"),
                "menu" => t["legal"] = json!(["做"]),
                "rule" => t["objective"] = json!(RULE.replace("0至999", "0至998")),
                "scene" => t["id"] = json!("00-23"),
                "step" => t["player_step"] = Value::Null,
                "preview" => t["visible_effects"] = Value::Null,
                "gap" => {
                    h.0.borrow_mut().mode = "offline";
                    assert!(a.command(&json!({"op":"observe"})).is_err());
                    h.0.borrow_mut().mode = "success";
                }
                "epoch" => h.0.borrow_mut().view["epoch"] = json!(99),
                "grant" => h.0.borrow_mut().view["active_methods"] = json!([]),
                _ => unreachable!(),
            }
            set(h, t);
            let v = observe(a);
            assert!(!note(&v).contains("修正估计"), "{event}: {v}");
            if event == "grant" {
                assert!(v["suggestion"].is_null());
                return;
            }
            for i in 4..=5 {
                set(h, trial(i, 2 * i));
                let v = compare(a, Some("做"));
                assert!(!note(&v).contains("修正估计"), "{event}: {v}");
            }
        });
    }
}

#[test]
fn same_event_count_or_identical_window_bounds_do_not_prove_same_context() {
    for rule in [
        RULE.replace("产=1至12时", "产=1至3时（温+1，产+0，电+0）；产=4至12时"),
        RULE.replace(
            "。读数不得",
            "。拍末限制：第1至3拍温=0至30；第4至12拍温=0至30。读数不得",
        ),
    ] {
        run(|h, a| {
            for i in 0..=7 {
                let mut t = trial(i, i * 2);
                t["objective"] = json!(rule);
                set(h, t);
                let v = compare(a, Some("做"));
                assert_eq!(note(&v).contains("修正估计："), i >= 6, "{v}");
            }
        });
    }
}

#[test]
fn correction_checks_all_coordinates_and_bounds_without_altering_authority() {
    // At turn 3 the declared next heat is 7 and the empirical estimate is
    // 8. The window ends at turn 4 so the uncorrected route remains viable.
    for (rule, start) in [
        (
            RULE.replace("。读数不得", "。拍末限制：第1至4拍温=0至7。读数不得"),
            0,
        ),
        (RULE.to_owned(), 992),
    ] {
        run(|h, a| {
            for i in 0..=3 {
                let mut t = trial(i, start + 2 * i);
                t["objective"] = json!(rule);
                // At the numeric ceiling, finish on turn 4.
                if start > 0 {
                    t["objective"] =
                        json!(rule.replace("产=12", "产=4").replace("电=0。", "电=8。"));
                }
                set(h, t);
                let v = compare(a, Some(if i == 3 { "另" } else { "做" }));
                if i == 3 {
                    assert_eq!(v["suggestion"]["reason"], "public_risk_detour");
                    assert!(note(&v).contains("超出读数范围或拍末限制"), "{v}");
                    assert!(!note(&v).contains("修正估计："));
                    let confirm = json!({"op":"confirm","ticket":v["suggestion"]["ticket"]});
                    h.0.borrow_mut().view["state_brief"]["trial"]["state"]["温"] = json!(2);
                    assert_eq!(a.command(&confirm), Err("stale_context"));
                }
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
fn equal_temperature_bias_does_not_hide_a_different_fourth_meter() {
    let rule = RULE
        .replace("电=0。", "电=0，压=0至30。")
        .replace("产+1）", "产+1，压+0）")
        .replace("电-1）", "电-1，压+0）")
        .replace("电+0）", "电+0，压+0）");
    run(|h, a| {
        for (i, p) in [0, 1, 2, 3, 5, 7, 9].into_iter().enumerate() {
            let mut t = trial(i as i64, i as i64 * 2);
            t["objective"] = json!(rule);
            t["state"]["压"] = json!(p);
            set(h, t);
            let v = compare(a, Some("做"));
            assert_eq!(note(&v).contains("修正估计："), i == 3 || i == 6, "{v}");
            if i == 3 {
                assert!(note(&v).contains("温+1，压+1"));
            }
            if i == 4 {
                assert!(note(&v).contains("暂停修正"));
            }
            if i == 6 {
                assert!(note(&v).contains("产=7，温=14，电=5，压=11"));
            }
        }
    });
}
