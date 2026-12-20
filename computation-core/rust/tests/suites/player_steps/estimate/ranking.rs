use super::{held, mix, session, set, trial, Mock, PLATFORM};
use serde_json::json;

// Replay whole-turn readings, not button definitions. Both menu orders also
// include a third control that is not evidence merely because it is visible.
fn project(force: i64, range: &str, left: u64, steps: &[(&str, i64)], reverse: bool) -> String {
    let mut result = String::new();
    session(Mock::default(), |h, a| {
        let mut current = force - steps.iter().map(|s| s.1).sum::<i64>();
        let mut menu = ["蓄力", "微调", "小幅调整", "起跳"];
        if reverse {
            menu.reverse();
        }
        for i in 0..=steps.len() {
            let key = i.checked_sub(1).map(|p| {
                current += steps[p].1;
                steps[p].0
            });
            let mut t = trial(i as u64, current, key);
            t["objective"] = json!(PLATFORM.replace("三至四", range));
            t["remaining"] = json!(left + (steps.len() - i) as u64);
            t["legal"] = json!(menu);
            t["state"] = json!({"力":current,"腾空":0,"落点":0,"落空":0});
            set(h, t);
            result = held(a);
        }
        assert_eq!(held(a), result);
        assert_eq!(
            a.command(&json!({"op":"confirm","ticket":"not-an-offer"})),
            Err("no_suggestion")
        );
    });
    result
}

const FAST: (&str, i64) = ("蓄力", -2);
const SLOW: (&str, i64) = ("微调", -1);
const BACK: (&str, i64) = ("小幅调整", 1);

#[test]
fn time_and_minimum_support_of_the_entire_route_select_the_first_move() {
    let steps = [FAST, FAST, SLOW, SLOW, SLOW];
    for (left, first, turns, reason) in [
        (6, "微调", 4, "每种调整至少观察了 3 次"),
        (5, "蓄力", 2, "比「微调」开头少用 1 拍"),
        (4, "蓄力", 2, "换「微调」就用完回合"),
        (3, "蓄力", 2, "另留 1 拍「起跳」。还要核对"),
    ] {
        let text = project(8, "三至四", left, &steps, false);
        assert_eq!(text, project(8, "三至四", left, &steps, true));
        assert!(text.contains(&format!("以「{first}」开头")), "{text}");
        assert!(
            text.contains(&format!("共需 {turns} 拍调整")) && text.contains(reason),
            "{text}"
        );
    }
    assert!(!project(8, "三至四", 2, &steps, false).contains("预计"));
    let proof = project(8, "三至四", 6, &[FAST, FAST, FAST, SLOW, SLOW], false);
    assert!(
        proof.contains("以「蓄力」开头") && proof.contains("每种调整至少观察了 3 次"),
        "{proof}"
    );

    // At 12 a route starting with the better witnessed small change
    // still requires the less witnessed large change to finish on time.
    let large = ("蓄力", -3);
    let mixed = project(12, "三至四", 6, &[large, large, SLOW, SLOW, SLOW], false);
    assert!(
        mixed.contains("以「蓄力」开头") && mixed.contains("少用 1 拍"),
        "{mixed}"
    );
}

#[test]
fn one_unit_risk_never_uses_an_unobserved_repair_or_the_finish_turn() {
    let steps = [FAST, FAST, FAST, SLOW, SLOW];
    let edge = project(8, "六至七", 6, &steps, false);
    assert!(
        edge.contains("以「微调」开头") && edge.contains("2 种，换「蓄力」有 1 种"),
        "{edge}"
    );
    let once = [BACK, FAST, FAST, FAST, SLOW, SLOW];
    assert_eq!(project(8, "六至七", 6, &once, true), edge);
    let twice = [BACK, BACK, FAST, FAST, FAST, SLOW, SLOW];
    for (left, clicks) in [(6, twice.as_slice()), (2, steps.as_slice())] {
        let note = project(8, "六至七", left, clicks, false);
        assert!(
            note.contains("以「蓄力」开头") && note.contains("至少观察了 3 次"),
            "{note}"
        );
    }
}

#[test]
fn check_both_ingredients_and_break_exact_ties_independently_of_button_order() {
    let tie = [SLOW, SLOW, FAST, FAST];
    let note = project(9, "三至四", 6, &tie, false);
    assert!(
        note.contains("以「蓄力」开头") && note.contains("并列"),
        "{note}"
    );
    assert_eq!(
        note,
        project(9, "三至四", 6, &[FAST, FAST, SLOW, SLOW], true)
    );
    for (both, pigment) in [("底液", "浓浆"), ("浓浆", "底液")] {
        session(Mock::default(), |h, a| {
            for (i, w, p, k) in [
                (0, 0, 0, None),
                (1, 1, 1, Some(both)),
                (2, 2, 2, Some(both)),
                (3, 2, 3, Some(pigment)),
                (4, 2, 4, Some(pigment)),
            ] {
                set(h, mix(i, w, p, k));
                let text = held(a);
                if i == 4 {
                    assert!(text.contains(&format!("以「{both}」开头")), "{text}");
                    assert!(
                        text.contains(&format!("3 种，换「{pigment}」有 1 种")),
                        "{text}"
                    );
                }
            }
        });
    }
}
