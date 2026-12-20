use super::{compare, observe, run, set, Agent, Mock, Value};
use serde_json::json;

const RULE: &str = "多表目标：产=5，温=0至20，电=0。按键效果：快（产+1，温+1，电-1）；稳（产+1，温+0，电-1）。按键前提：快（电=1至5）；稳（温=0至7，电=1至5）。拍末限制：第1至5拍温=0至8。读数不得为负。";

fn trial(rule: &str, turn: i64, heat: i64) -> Value {
    json!({"turn":turn,"status":"playing","remaining":5-turn,"id":"00-19",
        "objective":rule,"legal":["稳","快"],"state":{"温":heat,"电":5-turn,"产":turn},
        "player_step":{"turn":turn,"choice":(turn>0).then_some("快")}})
}

fn prepare(h: &Mock, a: &mut Agent<Mock>, rule: &str) {
    for i in 0..=3 {
        set(h, trial(rule, i, 2 * i));
        if i < 3 {
            let v = compare(a, Some("快"));
            assert_eq!(v["suggestion"]["reason"], "public_declared_plan");
        }
    }
}

#[test]
fn deviation_closes_the_later_gate_before_the_limit_is_exceeded() {
    run(|h, a| {
        prepare(h, a, RULE);
        // 6 -> 8 would still fit, but leaves only fast -> 10. Slow first
        // leaves both fast -> 7 and fast -> 8 admissible on the last turn.
        let v = compare(a, Some("稳"));
        let card = &v["suggestion"];
        assert_eq!(card["reason"], "public_risk_detour");
        assert!(card["explanation"].as_str().unwrap().contains("2 拍的走法"));
        assert!(card["explanation"]
            .as_str()
            .unwrap()
            .contains("产=4，温=6，电=1"));
        assert!(!card.to_string().contains("偏差"));
        let note = v["observed_change"].as_str().unwrap();
        assert!(note.contains("连续 3 次") && note.contains("后续"));
        assert!(!note.contains("修正估计"));
        assert_eq!(observe(a)["suggestion"], *card);
        // Player ignores the suggestion. The old offset disappears.
        set(h, trial(RULE, 4, 7));
        let next = compare(a, Some("快"));
        assert_eq!(next["suggestion"]["reason"], "public_declared_plan");
        assert!(next["observed_change"]
            .as_str()
            .unwrap()
            .contains("暂停修正"));
        assert_eq!(
            a.command(&json!({"op":"confirm","ticket":card["ticket"]})),
            Err("invalid_confirmation")
        );
    });
}

#[test]
fn denied_detour_and_immediate_or_future_overflow_retire_the_old_offer() {
    // Both unadjusted plans fit: the tighter limit ends after turn 4.
    for rule in [
        RULE.replace("第1至5拍温=0至8", "第1至4拍温=0至7"),
        RULE.to_owned(),
    ] {
        run(|h, a| {
            let mut ticket = Value::Null;
            for i in 0..=3 {
                let mut t = trial(&rule, i, 2 * i);
                t["legal"] = json!(["快", "未知"]);
                set(h, t);
                if i < 3 {
                    ticket = compare(a, Some("快"))["suggestion"]["ticket"].clone();
                }
            }
            let v = compare(a, None);
            assert!(v["advice_explanation"]
                .as_str()
                .unwrap()
                .contains("若近期偏差延续"));
            assert_eq!(
                a.command(&json!({"op":"confirm","ticket":ticket})),
                Err("no_suggestion")
            );
            assert!(!h
                .0
                .borrow()
                .calls
                .iter()
                .any(|(op, _)| op == "queue.submit"));
        });
    }
}

#[test]
fn later_context_changes_do_not_inherit_the_delta_but_keep_the_accumulated_heat() {
    for rule in [
        RULE.replace("0至8。", "0至10。"),
        RULE.replace("第1至5拍温=0至8", "第1至4拍温=0至9；第5拍温=0至9"),
        RULE.replace(
            "。拍末限制",
            "。按后依次触发：产=5时（产+0，温-1，电+0）。拍末限制",
        ),
    ] {
        run(|h, a| {
            prepare(h, a, &rule);
            let v = compare(a, Some("快"));
            assert_eq!(v["suggestion"]["reason"], "public_declared_plan");
            assert!(v["observed_change"]
                .as_str()
                .unwrap()
                .contains("修正估计：产=4，温=8"));
        });
    }
    run(|h, a| {
        let rule = RULE.replace("第1至5拍温=0至8", "第1至4拍温=0至8；第5拍温=0至8");
        prepare(h, a, &rule);
        // Even with no extra heat on beat 5, beat 4 already left us at 8.
        assert_eq!(
            compare(a, Some("稳"))["suggestion"]["reason"],
            "public_risk_detour"
        );
    });
}

#[test]
fn a_longer_plan_needs_real_time_and_cannot_assume_a_favorable_deviation() {
    let rule="多表目标：产=10，温=0至20。按键效果：快（产+2，温+1）；稳（产+1，温+0）。按键前提：稳（温=0至7）。拍末限制：第1至6拍温=0至8。读数不得为负。";
    for budget in [5, 6] {
        run(|h, a| {
            for i in 0..=3 {
                let mut t = trial(rule, i, 2 * i);
                t["state"] = json!({"产":2*i,"温":2*i});
                t["remaining"] = json!(budget - i);
                set(h, t);
                if i < 3 {
                    compare(a, Some("快"));
                }
            }
            // Only 1+1+2 fits both trajectories. A different first
            // step alone does not justify the ticket with two turns left.
            let v = compare(a, (budget == 6).then_some("稳"));
            if budget == 6 {
                assert!(v["suggestion"]["explanation"]
                    .as_str()
                    .unwrap()
                    .contains("3 拍的走法"));
            } else {
                assert!(v["advice_explanation"]
                    .as_str()
                    .unwrap()
                    .contains("偏差延续"));
            }
        });
    }
    run(|h, a| {
        let rule = RULE.replace("产=5，", "产=8，").replace("电=0。", "电=1。");
        for i in 0..=3 {
            let mut t = trial(&rule, i, i);
            t["state"]["产"] = json!(2 * i);
            t["remaining"] = json!(4 - i);
            set(h, t);
            // Extra output can never replace a missing public path.
            let v = compare(a, None);
            assert!(v["advice_explanation"]
                .as_str()
                .unwrap()
                .contains("未找到能核实的完整路线"));
        }
    });
}

#[test]
fn risk_ticket_requires_same_resident_evidence_and_only_submits_the_first_edge() {
    for lost in [true, false] {
        run(|h, a| {
            prepare(h, a, RULE);
            let v = compare(a, Some("稳"));
            let confirm = json!({"op":"confirm","ticket":v["suggestion"]["ticket"]});
            if lost {
                let rev = h.0.borrow().view["rev"].clone();
                h.0.borrow_mut().view["rev"] = json!(1);
                assert_eq!(a.command(&json!({"op":"observe"})), Err("stale_context"));
                h.0.borrow_mut().view["rev"] = rev;
                assert_eq!(a.command(&confirm), Err("stale_context"));
                assert_eq!(observe(a)["suggestion"]["choice"], "快");
            } else {
                assert_eq!(a.command(&confirm).unwrap()["queue_state"], "completed");
                assert_eq!(a.command(&confirm), Err("no_suggestion"));
            }
            let d = h.0.borrow();
            let sent: Vec<_> = d
                .calls
                .iter()
                .filter(|(op, _)| op == "queue.submit")
                .collect();
            assert_eq!(sent.len(), usize::from(!lost));
            if !lost {
                assert_eq!(
                    sent[0].1["steps"],
                    json!([{"step_index":0,"method_id":"#40","actor":"player","args":{"choice":"稳"}}])
                );
            }
        });
    }
}
