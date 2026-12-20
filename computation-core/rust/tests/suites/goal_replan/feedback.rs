use super::{compare, observe, run, set, Agent, Mock, Value};
use serde_json::json;

const RULE:&str="多表目标：产=10，温=8。按键效果：快（产+2，温+1）；精（产+2，温+2）；稳（产+1，温+0）。按键前提：精（温=0至6）。拍末限制：第1至8拍温=0至8。读数不得为负。";

fn trial(rule: &str, turn: i64, remaining: i64) -> Value {
    json!({"turn":turn,"status":"playing","remaining":remaining,"id":"00-18",
        "objective":rule,"legal":["稳","精","快"],"state":{"产":2*turn,"温":2*turn},
        "player_step":{"turn":turn,"choice":(turn>0).then_some("快")}})
}

fn prepare(h: &Mock, a: &mut Agent<Mock>, rule: &str, end: i64, count: i64, left: i64) {
    for turn in end - count..=end {
        set(h, trial(rule, turn, end - turn + left));
        if turn != end {
            observe(a);
        }
    }
}

#[test]
fn keep_the_faster_step_only_with_a_verified_exit_on_both_readings() {
    for heat in [7, 8] {
        run(|h, a| {
            prepare(h, a, RULE, 3, 3, 3);
            let v = compare(a, Some("快"));
            let card = &v["suggestion"];
            assert_eq!(card["reason"], "public_risk_recheck");
            assert!(card["explanation"].as_str().unwrap().contains("2 拍的走法"));
            assert!(card["explanation"].as_str().unwrap().contains("产=8，温=7"));
            assert!(!card.to_string().contains("连续"));
            assert!(!card.to_string().contains("偏差"));
            let note = v["observed_change"].as_str().unwrap();
            assert!(note.contains("修正估计：产=8，温=8") && note.contains("不增加拍数"));
            assert_eq!(compare(a, Some("快"))["suggestion"], *card);
            // After the press, the real menu has lost the precise button.
            let mut next = trial(RULE, 4, 2);
            next["state"]["温"] = json!(heat);
            next["legal"] = json!(["稳", "快"]);
            set(h, next);
            let v = compare(a, Some(if heat == 7 { "快" } else { "稳" }));
            assert_eq!(v["suggestion"]["reason"], "public_declared_plan");
            assert_eq!(
                a.command(&json!({"op":"confirm","ticket":card["ticket"]})),
                Err("invalid_confirmation")
            );
        });
    }
}

#[test]
fn same_panel_different_evidence_and_different_cost() {
    let rule = RULE
        .replace("产=10，温=8", "产=12，温=10")
        .replace("温=0至8", "温=0至10")
        .replace("温=0至6", "温=0至8");
    // All cases end at identical readings and have four moves.
    // The fourth repeated offset removes the tie allowance, not a strict win.
    for (count, output, choice, reason) in [
        (2, 2, "快", "public_declared_plan"),
        (3, 2, "快", "public_risk_recheck"),
        (4, 2, "精", "public_risk_detour"),
        (4, 1, "快", "public_risk_recheck"),
        (4, 3, "精", "public_risk_detour"),
    ] {
        run(|h, a| {
            let rule = rule.replace("精（产+2", &format!("精（产+{output}"));
            prepare(h, a, &rule, 4, count, 4);
            let v = compare(a, Some(choice));
            assert_eq!(v["suggestion"]["reason"], reason, "{v}");
        });
    }
}

#[test]
fn no_extra_time_no_new_authority_and_no_blind_retries() {
    for (rule, left, expected) in [
        (RULE.to_owned(), 2, None),
        (RULE.replace("稳（产+1", "稳（产+2"), 3, Some("精")),
        // The extra unit of output is missing too: the observed step
        // would need four more presses, worse than changing course now.
        (
            RULE.replace("快（产+2", "快（产+3")
                .replace("产=10，温=8", "产=12，温=8")
                .replace("精（产+2", "精（产+4"),
            4,
            Some("精"),
        ),
    ] {
        run(|h, a| {
            prepare(h, a, &rule, 3, 3, left);
            let v = compare(a, expected);
            if expected.is_some() {
                assert_eq!(v["suggestion"]["reason"], "public_risk_detour");
            } else {
                assert!(v["advice_explanation"]
                    .as_str()
                    .unwrap()
                    .contains("偏差延续"));
            }
        });
    }
}

#[test]
fn a_recheck_ticket_cannot_fall_back_to_the_same_nominal_button() {
    for action in ["confirm", "lose", "refresh", "decline"] {
        run(|h, a| {
            prepare(h, a, RULE, 3, 3, 3);
            let v = compare(a, Some("快"));
            assert_eq!(v["suggestion"]["reason"], "public_risk_recheck");
            let ticket = &v["suggestion"]["ticket"];
            let confirm = json!({"op":"confirm","ticket":ticket});
            match action {
                "confirm" => {
                    assert_eq!(a.command(&confirm).unwrap()["queue_state"], "completed");
                    assert_eq!(a.command(&confirm), Err("no_suggestion"));
                }
                "decline" => {
                    a.command(&json!({"op":"decline","ticket":ticket})).unwrap();
                    assert_eq!(a.command(&confirm), Err("no_suggestion"));
                    assert!(observe(a)["suggestion"].is_null());
                }
                _ => {
                    let rev = h.0.borrow().view["rev"].clone();
                    h.0.borrow_mut().view["rev"] = json!(1);
                    assert_eq!(a.command(&json!({"op":"observe"})), Err("stale_context"));
                    h.0.borrow_mut().view["rev"] = rev;
                    if action == "lose" {
                        assert_eq!(a.command(&confirm), Err("stale_context"));
                    }
                    let next = compare(a, Some("快"));
                    assert_eq!(next["suggestion"]["reason"], "public_declared_plan");
                    assert_ne!(&next["suggestion"]["ticket"], ticket);
                    assert_eq!(a.command(&confirm), Err("invalid_confirmation"));
                }
            }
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
                    json!([{"step_index":0,"method_id":"#40","actor":"player","args":{"choice":"快"}}])
                );
            }
        });
    }
}
