use super::{held, session, set, trial, watch, Mock, Value, PLATFORM};
use serde_json::json;

fn force(turn: u64, n: i64, key: &str) -> Value {
    let mut t = trial(turn, 0, (turn != 0).then_some(key));
    t["objective"] = json!(PLATFORM);
    t["legal"] = json!(["微调", "蓄力", "起跳"]);
    t["state"] = json!({"力":n});
    t
}

#[test]
fn identical_clicks_distinguish_a_spike_a_step_and_oscillation() {
    for (readings, recovery) in [
        ([16, 15, 14, 12, 11, 10, 9], Some((6, 8))),
        ([16, 15, 14, 12, 10, 8, 6], Some((5, 6))),
        ([16, 15, 14, 12, 11, 9, 8], None),
    ] {
        session(Mock::default(), |h, a| {
            for (turn, n) in readings.into_iter().enumerate() {
                set(h, force(turn as u64, n, "微调"));
                let note = held(a);
                assert_eq!(note, held(a)); // polling is not a new sample
                let recovered = recovery.is_some_and(|(first, _)| turn >= first);
                assert_eq!(
                    note.contains("下一拍预计"),
                    turn == 2 || recovered,
                    "{turn}: {note}"
                );
                assert_eq!(note.contains("按新读数恢复估算"), recovered);
                if turn == 3 {
                    assert!(note.contains("推算应为力度 13，实际为力度 12。已停止"));
                }
                if let Some((first, next)) = recovery {
                    if turn == first {
                        assert!(
                            note.contains("「微调」3 次")
                                && note.contains(&format!("预计为力度 {next}，")),
                            "{note}"
                        );
                    }
                }
            }
        });
    }
}

#[test]
fn a_second_break_compares_with_the_relearned_rate_not_the_original() {
    session(Mock::default(), |h, a| {
        for (i, n) in [16, 15, 14, 12, 10, 8, 7, 6, 5].into_iter().enumerate() {
            set(h, force(i as u64, n, "微调"));
            let note = held(a);
            assert_eq!(note.contains("预计"), matches!(i, 2 | 5 | 8), "{i}: {note}");
            match i {
                6 => assert!(
                    note.contains("前 3 次「微调」")
                        && note.contains("推算应为力度 6，实际为力度 7")
                ),
                7 => assert!(note.contains("需要 3 次一致")),
                8 => assert!(note.contains("预计为力度 4")),
                _ => {}
            }
        }
        set(h, force(9, 4, "微调"));
        assert_eq!(watch(a)["suggestion"]["choice"], "起跳");
    });
}

#[test]
fn old_sibling_doses_cannot_complete_a_new_segment_even_as_the_window_rolls() {
    session(Mock::default(), |h, a| {
        // After the fifth click the water button no longer adds pigment.
        // Both components must be witnessed again to project the final mix.
        for (turn, (w, p, key)) in [
            (0, 0, ""),
            (1, 1, "底液"),
            (2, 2, "底液"),
            (2, 3, "浓浆"),
            (2, 4, "浓浆"),
            (3, 4, "底液"),
            (4, 4, "底液"),
            (5, 4, "底液"),
            (5, 5, "浓浆"),
            (5, 6, "浓浆"),
            (5, 7, "浓浆"),
        ]
        .into_iter()
        .enumerate()
        {
            let mut t = trial(turn as u64, w, (turn != 0).then_some(key));
            t["objective"] = json!("染料浓度是色素与水的比例，订单需要六份水配八份色素。");
            t["legal"] = json!(["浓浆", "底液", "封缸"]);
            t["state"] = json!({"水":w,"色素":p,"封缸":0});
            set(h, t);
            let note = held(a);
            if turn == 5 {
                assert!(note.contains("推算应为水 3、色素 5，实际为水 3、色素 4"));
            }
            if turn > 4 {
                assert_eq!(note.contains("预计"), turn == 10, "{turn}: {note}");
            }
            if turn == 10 {
                assert!(note.contains("预计为水 6、色素 7") && note.contains("2 拍调整"));
            }
        }
    });
}

#[test]
fn evicting_the_older_rate_does_not_waive_the_third_matching_measurement() {
    session(Mock::default(), |h, a| {
        for i in 0..=10 {
            let (n, key) = match i {
                0 => (13, ""),
                1 => (12, "微调"),
                2..=7 => (12, "蓄力"),
                8 => (10, "微调"),
                9 => (8, "微调"),
                _ => (6, "微调"),
            };
            set(h, force(i, n, key));
            let note = held(a);
            assert_eq!(note.contains("预计"), i == 10, "{i}: {note}");
        }
    });
}

#[test]
fn recovery_still_needs_nonzero_progress_a_complete_route_and_fresh_evidence() {
    for case in [
        "zero",
        "overshoot",
        "time",
        "preview",
        "menu",
        "epoch",
        "unknown_button",
    ] {
        session(Mock::default(), |h, a| {
            let seq = match case {
                "zero" => [16, 15, 14, 14, 14, 14],
                "overshoot" => [16, 15, 14, 11, 8, 5],
                _ => [16, 15, 14, 12, 10, 8],
            };
            for (i, n) in seq.into_iter().enumerate() {
                let mut t = force(i as u64, n, "微调");
                if case == "time" {
                    t["remaining"] = json!(7 - i);
                }
                if case == "unknown_button" {
                    t["legal"] = json!(["微调", "蓄力", "起跳", "等待"]);
                }
                if i == 4 {
                    match case {
                        "preview" => t["visible_effects"] = Value::Null,
                        "menu" => t["legal"] = json!(["起跳", "蓄力", "微调"]),
                        "epoch" => h.0.borrow_mut().view["epoch"] = json!(2),
                        "unknown_button" => t["player_step"]["choice"] = json!("等待"),
                        _ => {}
                    }
                }
                set(h, t);
                let note = held(a);
                if i >= 3 {
                    assert!(!note.contains("预计"), "{case}: {note}");
                }
            }
        });
    }
}
