use super::{compare, observe, run, set, Value};
use serde_json::json;

fn winch(turn: u64, key: Option<&str>, brake: u64, height: u64) -> Value {
    json!({"turn":turn,"status":"playing","remaining":10-turn,"id":"00-10",
        "objective":"一人压下闸柄，另一人起吊；闸只维持一次起吊，连拉会滑到底。",
        "legal":["提升","压下手柄","查看"],"state":{"闸已压下":brake,"高度":height},
        "player_step":{"turn":turn,"choice":key}})
}

fn batch(turn: u64, key: Option<&str>, mark: u64) -> Value {
    json!({"turn":turn,"status":"playing","remaining":8-turn,"id":"00-11",
        "objective":"质检把第三件标为返工件，普通装箱不会消除标记，错装无法追回。",
        "legal":["装箱","复检","查看"],"state":{"生产":3,"返工":mark,"装箱":0,"拒收":0},
        "player_step":{"turn":turn,"choice":key}})
}

#[test]
fn same_phase_pauses_only_attempted_button_and_does_not_count_refreshes() {
    run(|h, a| {
        for (i, key, brake, height, next) in [
            (0, None, 0, 0, Some("压下手柄")),
            (1, Some("查看"), 0, 0, Some("压下手柄")),
            (2, Some("查看"), 0, 0, Some("压下手柄")),
            (3, Some("压下手柄"), 0, 0, Some("压下手柄")),
            (4, Some("查看"), 0, 0, Some("压下手柄")),
            (5, Some("压下手柄"), 0, 0, None),
            (6, Some("压下手柄"), 1, 0, Some("提升")),
            (7, Some("提升"), 0, 1, Some("压下手柄")),
            (8, Some("压下手柄"), 1, 1, Some("提升")),
            (9, Some("提升"), 1, 2, Some("提升")),
        ] {
            let frame = winch(i, key, brake, height);
            set(h, frame.clone());
            let v = compare(a, next);
            if i == 3 {
                set(h, frame);
                compare(a, next);
            }
            if i == 5 {
                assert!(v["advice_explanation"]
                    .as_str()
                    .unwrap()
                    .contains("暂停重复操作"));
                assert_eq!(
                    a.command(&json!({"op":"confirm","ticket":"absent"})),
                    Err("no_suggestion")
                );
            }
            if i == 7 {
                let note = v["observed_change"].as_str().unwrap();
                assert!(note.contains("高度上升") && note.contains("重新压闸"));
            }
        }
        // A visible height alone is never a completion criterion.
        assert_eq!(observe(a)["status"], "Playing");
    });
}

#[test]
fn lost_brake_is_not_evidence_of_a_lift_and_a_menu_change_breaks_the_run() {
    run(|h, a| {
        set(h, winch(0, None, 1, 1));
        compare(a, Some("提升"));
        set(h, winch(1, Some("提升"), 0, 1));
        let v = compare(a, Some("压下手柄"));
        assert!(v["observed_change"]
            .as_str()
            .unwrap()
            .contains("不能确认高度上升"));
        for i in 2..=5 {
            let mut t = winch(i, Some("压下手柄"), 0, 1);
            if i >= 4 {
                t["legal"] = json!(["压下手柄"]);
            }
            set(h, t);
            compare(a, (i != 3).then_some("压下手柄"));
        }
    });
}

#[test]
fn incomplete_stage_breaks_history_even_when_the_old_button_stays_legal() {
    for boundary in ["batch", "preview", "unknown"] {
        run(|h, a| {
            for i in 0..=4 {
                let mut t = batch(i, (i > 0).then_some("复检"), 3);
                if i == 2 {
                    match boundary {
                        "batch" => t["state"]["生产"] = json!(2),
                        "preview" => t["visible_effects"] = Value::Null,
                        _ => t["state"]["返工"] = json!(4),
                    }
                }
                set(h, t);
                let v = compare(a, (i != 2).then_some("复检"));
                if matches!(i, 2 | 3) {
                    assert!(v["observed_change"].is_null(), "{boundary} {i}: {v}");
                }
            }
        });
    }
}

#[test]
fn cleared_mark_can_return_and_only_the_latest_confirmed_step_is_sent() {
    run(|h, a| {
        set(h, batch(0, None, 3));
        compare(a, Some("复检"));
        set(h, batch(1, Some("复检"), 3));
        compare(a, Some("复检"));
        set(h, batch(2, Some("复检"), 3));
        let hold = compare(a, None);
        assert!(hold["advice_explanation"]
            .as_str()
            .unwrap()
            .contains("暂停重复操作"));
        let mut clear = batch(3, Some("复检"), 0);
        clear["legal"] = json!(["装箱", "查看"]);
        set(h, clear);
        let pack = compare(a, Some("装箱"));
        assert!(pack["observed_change"]
            .as_str()
            .unwrap()
            .contains("返工标记已清除"));
        set(h, batch(4, Some("查看"), 3));
        let again = compare(a, Some("复检"));
        assert!(again["observed_change"]
            .as_str()
            .unwrap()
            .contains("返工标记再次出现"));
        assert_eq!(
            a.command(&json!({"op":"confirm","ticket":pack["suggestion"]["ticket"]})),
            Err("invalid_confirmation")
        );
        let confirm = json!({"op":"confirm","ticket":again["suggestion"]["ticket"]});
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
            json!([{"step_index":0,"method_id":"#40","actor":"player","args":{"choice":"复检"}}])
        );
    });
}

#[test]
fn readiness_and_current_permission_must_both_survive_confirmation() {
    for changed in ["mark", "menu"] {
        run(|h, a| {
            set(h, batch(0, None, 0));
            let card = compare(a, Some("装箱"));
            {
                let mut d = h.0.borrow_mut();
                let t = &mut d.view["state_brief"]["trial"];
                if changed == "mark" {
                    t["state"]["返工"] = json!(3);
                } else {
                    t["legal"] = json!(["复检"]);
                }
            }
            let confirm = json!({"op":"confirm","ticket":card["suggestion"]["ticket"]});
            assert_eq!(a.command(&confirm), Err("stale_context"));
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
fn no_menu_fallback_on_short_budget_ambiguous_evidence_or_invalid_preview() {
    for mut t in [winch(0, None, 0, 0), batch(0, None, 3)] {
        run(|h, a| {
            t["remaining"] = json!(1);
            set(h, t);
            let v = compare(a, None);
            assert!(v["advice_explanation"]
                .as_str()
                .unwrap()
                .contains("至少还需 2 拍"));
        });
    }
    for case in [
        "missing",
        "duplicate",
        "extra",
        "negative",
        "negated",
        "other",
        "wrong",
        "packed",
        "rejected",
        "preview",
    ] {
        run(|h, a| {
            let mut t = winch(0, None, 0, 0);
            match case {
                "missing" => t["legal"] = json!(["提升"]),
                "duplicate" => t["legal"] = json!(["压柄", "压下手柄"]),
                "extra" => t["state"]["压闸"] = json!(0),
                "negative" => t["state"]["高度"] = json!(-1),
                "negated" => {
                    t["objective"] =
                        json!(format!("不要照做：{}", t["objective"].as_str().unwrap()))
                }
                "other" => {
                    t = batch(0, None, 0);
                    t["state"]["生产"] = json!(2);
                }
                "wrong" => t = batch(0, None, 2),
                "packed" => {
                    t = batch(0, None, 0);
                    t["state"]["装箱"] = json!(1);
                }
                "rejected" => {
                    t = batch(0, None, 0);
                    t["state"]["拒收"] = json!(1);
                }
                _ => t["visible_effects"] = Value::Null,
            }
            set(h, t);
            let v = compare(a, None);
            if case == "preview" {
                assert!(v["advice_explanation"].as_str().unwrap().contains("预览"));
            }
            assert!(v["observed_change"].is_null());
        });
    }
}
