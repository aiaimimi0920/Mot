use super::{ask, held, mix, session, set, trial, watch, Agent, Mock, Value, PLATFORM};
use serde_json::json;

fn frame(turn: u64, force: i64, key: &str, budget: u64) -> Value {
    let mut t = trial(turn, force, (turn != 0).then_some(key));
    t["objective"] = json!(PLATFORM.replace("三至四", "四至四"));
    t["remaining"] = json!(budget - turn);
    t["legal"] = json!(["蓄力", "起跳", "微调", "小幅调整"]);
    t["state"] = json!({"力":force,"腾空":0,"落点":0,"落空":0});
    t
}

fn prepare(h: &Mock, a: &mut Agent<Mock>, budget: u64) -> String {
    for (i, n) in [24, 22, 20, 18, 15].into_iter().enumerate() {
        let key = if i < 4 { "蓄力" } else { "微调" };
        set(h, frame(i as u64, n, key, budget));
        held(a);
    }
    set(h, frame(5, 12, "微调", budget));
    held(a)
}

#[test]
fn confirmed_first_step_breaks_only_a_real_tie_and_expires_on_the_next_click() {
    session(Mock::default(), |h, a| {
        let before = prepare(h, a, 9);
        assert!(
            before.contains("以「微调」开头，下一拍预计为力度 9"),
            "{before}"
        );
        let now = frame(6, 9, "微调", 9);
        set(h, now.clone());
        let note = held(a);
        assert!(
            note.contains("上拍「微调」的读数吻合") && note.contains("和「蓄力」开头的路线并列"),
            "{note}"
        );
        assert!(
            note.contains("以「微调」开头，下一拍预计为力度 6"),
            "{note}"
        );
        set(h, now); // lease refresh must neither consume nor replace the prior
        assert_eq!(held(a), note);
        assert_eq!(held(a), note);
        set(h, frame(7, 6, "微调", 9));
        let note = held(a);
        assert!(
            note.contains("再按「微调」已推不出完整路线") && note.contains("以「蓄力」开头"),
            "{note}"
        );
        assert_eq!(
            a.command(&json!({"op":"confirm","ticket":"not-an-offer"})),
            Err("no_suggestion")
        );
        set(h, frame(8, 4, "蓄力", 9));
        assert_eq!(ask(a)["choice"], "起跳");
        assert_eq!(watch(a)["suggestion"]["reason"], "public_finish");
    });
}

#[test]
fn a_verified_move_loses_to_slack_or_safety_but_not_to_canonical_order() {
    for (budget, next, reason) in [
        (10, "微调", "换「蓄力」就用完回合"),
        (11, "蓄力", "至少观察了 4 次"),
    ] {
        session(Mock::default(), |h, a| {
            assert!(prepare(h, a, budget).contains("以「蓄力」开头"));
            set(h, frame(6, 10, "蓄力", budget));
            let note = held(a);
            assert!(
                note.contains("上拍「蓄力」的读数吻合") && note.contains(reason),
                "{note}"
            );
            assert!(note.contains(&format!("以「{next}」开头")), "{note}");
        });
    }
    // The verified button drops to third. Explain the tradeoff against
    // that button, not just the runner-up which ties with the new first.
    session(Mock::default(), |h, a| {
        for (i, (n, key)) in [
            (22, ""),
            (19, "蓄力"),
            (16, "蓄力"),
            (15, "微调"),
            (14, "微调"),
            (12, "小幅调整"),
            (10, "小幅调整"),
        ]
        .into_iter()
        .enumerate()
        {
            set(h, frame(i as u64, n, key, 10));
            held(a);
        }
        assert!(held(a).contains("以「蓄力」开头"));
        set(h, frame(7, 7, "蓄力", 10));
        let note = held(a);
        assert!(
            note.contains("以「微调」开头") && note.contains("2 种，换「蓄力」有 1 种"),
            "{note}"
        );
    });
}

#[test]
fn a_different_press_is_not_a_hit_even_if_the_meter_matches_and_a_miss_still_retracts() {
    for (key, n, reason) in [
        ("蓄力", 10, "没有验证上拍的「微调」"),
        ("小幅调整", 9, "没有验证上拍的「微调」"),
        ("小幅调整", 13, "暂停估算"),
        ("微调", 8, "推算应为力度 9，实际为力度 8。已停止"),
        ("蓄力", 9, "推算应为力度 10，实际为力度 9。已停止"),
    ] {
        session(Mock::default(), |h, a| {
            prepare(h, a, 9);
            set(h, frame(6, n, key, 9));
            let note = held(a);
            assert!(note.contains(reason) && !note.contains("吻合"), "{note}");
            assert_eq!(
                note.contains("预计"),
                reason.starts_with("没有验证"),
                "{note}"
            );
        });
    }
}

#[test]
fn a_cut_or_question_alone_never_preserves_a_route() {
    for cut in ["preview", "epoch", "menu", "ask_only", "refresh", "unknown"] {
        session(Mock::default(), |h, a| {
            prepare(h, a, 9);
            let mut t = frame(6, 9, "微调", 9);
            match cut {
                "preview" => t["visible_effects"] = Value::Null,
                "epoch" => h.0.borrow_mut().view["epoch"] = json!(2),
                "menu" => t["legal"] = json!(["微调", "蓄力", "起跳"]),
                "ask_only" => {
                    set(h, t);
                    assert!(ask(a)["observed_change"]
                        .as_str()
                        .unwrap()
                        .contains("读数吻合"));
                    t = frame(7, 6, "微调", 9);
                }
                "refresh" => t = frame(5, 11, "微调", 9),
                _ => t["player_step"]["choice"] = json!("等待"),
            }
            set(h, t);
            let note = held(a);
            assert!(
                !note.contains("上拍") && !note.contains("预计"),
                "{cut}: {note}"
            );
        });
    }
}

#[test]
fn mix_review_checks_both_gauges_before_claiming_a_match() {
    for pigment in [5, 6] {
        session(Mock::default(), |h, a| {
            for (i, w, p, k) in [
                (0, 0, 0, None),
                (1, 1, 1, Some("底液")),
                (2, 2, 2, Some("底液")),
                (3, 2, 3, Some("浓浆")),
                (4, 2, 4, Some("浓浆")),
            ] {
                set(h, mix(i, w, p, k));
                held(a);
            }
            set(h, mix(5, 3, pigment, Some("底液")));
            let note = held(a);
            assert_eq!(
                note.contains("上拍「底液」的读数吻合"),
                pigment == 5,
                "{note}"
            );
            assert_eq!(note.contains("已停止"), pigment == 6, "{note}");
        });
    }
}
