use super::{compare, observe, run, set, Value};
use serde_json::json;

const GATE: &str = "从入口带上铭牌通过单向闸，交给闸外管理员。";
const RAIL: &str = "先搭乘支线再换干线。联票只有检票后才能换乘，出发后检票口关闭。";

fn gate(turn: u64, button: Option<&str>, badge: u64, room: u64) -> Value {
    json!({"turn":turn,"status":"playing","remaining":7-turn,"id":"00-07",
        "objective":GATE,"legal":["交牌","穿闸","取牌"],"state":{"铭牌":badge,"房间":room,"交付":0},
        "player_step":{"turn":turn,"choice":button}})
}

#[test]
fn each_phase_uses_settled_evidence_even_when_the_last_button_disappears() {
    run(|h, a| {
        let mut old = Value::Null;
        for (i, key, ready, room, menu, expected, note) in [
            (0, None, 0, 0, json!(["穿闸", "取牌"]), "取牌", ""),
            (
                1,
                Some("取牌"),
                1,
                0,
                json!(["整理", "穿闸"]),
                "穿闸",
                "准备条件已核实",
            ),
            (
                2,
                Some("整理"),
                0,
                0,
                json!(["取牌", "穿闸"]),
                "取牌",
                "回到准备阶段",
            ),
            (
                3,
                Some("取牌"),
                1,
                0,
                json!(["穿闸"]),
                "穿闸",
                "准备条件已核实",
            ),
            (
                4,
                Some("穿闸"),
                1,
                1,
                json!(["交牌"]),
                "交牌",
                "收尾尚未完成",
            ),
        ] {
            let mut t = gate(i, key, ready, room);
            t["legal"] = menu;
            t["remaining"] = json!(5 - i);
            set(h, t);
            let v = compare(a, Some(expected));
            let card = &v["suggestion"];
            assert_ne!(card["ticket"], old);
            assert_eq!(observe(a)["suggestion"], *card);
            if i > 0 {
                assert!(v["observed_change"].as_str().unwrap().contains(note), "{v}");
                assert_eq!(
                    a.command(&json!({"op":"confirm","ticket":old})),
                    Err("invalid_confirmation")
                );
            }
            old = card["ticket"].clone();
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
fn full_budget_includes_handoff_and_missing_or_ambiguous_evidence_is_not_authority() {
    for (badge, room, left, why) in [
        (0, 0, 2, "至少还需 3 拍"),
        (1, 0, 1, "至少还需 2 拍"),
        (0, 1, 3, "已经离开起点"),
    ] {
        run(|h, a| {
            let mut t = gate(0, None, badge, room);
            t["remaining"] = json!(left);
            set(h, t);
            let v = compare(a, None);
            assert!(v["advice_explanation"].as_str().unwrap().contains(why));
        });
    }
    for case in [
        "mark",
        "blind",
        "ambiguous",
        "missing",
        "extra",
        "invalid",
        "negated",
        "preview",
        "result",
    ] {
        run(|h, a| {
            let mut t = gate(0, None, 1, 1);
            match case {
                "mark" => t["state"]["交付"] = json!(1),
                "blind" => t["state"]["交付"] = Value::Null,
                "ambiguous" => t["legal"] = json!(["交牌", "交付通行牌"]),
                "missing" => t["legal"] = json!(["取牌", "穿闸"]),
                "extra" => t["state"]["通行牌"] = json!(1),
                "invalid" => t["state"]["房间"] = json!(2),
                "negated" => t["objective"] = json!(format!("不要照做：{GATE}")),
                "preview" => t["visible_effects"] = Value::Null,
                _ => t["state"] = json!({"铭牌":1,"房间":1}),
            }
            set(h, t);
            let v = compare(a, None);
            if case == "mark" {
                assert!(v["advice_explanation"]
                    .as_str()
                    .unwrap()
                    .contains("等游戏确认"));
            }
            if case == "preview" {
                assert!(v["advice_explanation"].as_str().unwrap().contains("预览"));
            }
            assert_eq!(
                a.command(&json!({"op":"confirm","ticket":"absent"})),
                Err("no_suggestion")
            );
        });
    }
}

#[test]
fn repeat_stalls_pause_only_until_real_progress_and_never_advance_on_polling() {
    run(|h, a| {
        set(h, gate(0, None, 0, 0));
        compare(a, Some("取牌"));
        set(h, gate(1, Some("取牌"), 0, 0));
        compare(a, Some("取牌"));
        compare(a, Some("取牌"));
        set(h, gate(2, Some("取牌"), 0, 0));
        let paused = compare(a, None);
        assert!(paused["advice_explanation"]
            .as_str()
            .unwrap()
            .contains("暂停重复操作"));
        set(h, gate(3, Some("取牌"), 1, 0));
        compare(a, Some("穿闸"));
    });
}

#[test]
fn interrupted_or_fresh_session_resumes_from_current_meters_not_prior_authority() {
    for cut in ["epoch", "gap", "preview", "objective"] {
        run(|h, a| {
            let mut before = gate(0, None, 0, 0);
            if cut == "preview" {
                before["visible_effects"] = Value::Null;
            }
            if cut == "objective" {
                before["objective"] = json!(GATE.replace("带上", "携带"));
            }
            set(h, before);
            observe(a);
            if cut == "epoch" {
                h.0.borrow_mut().view["epoch"] = json!(2);
            }
            let mut after = gate(if cut == "gap" { 2 } else { 1 }, Some("取牌"), 1, 0);
            after["legal"] = json!(["穿闸"]);
            set(h, after);
            let v = compare(a, Some("穿闸"));
            assert!(v["observed_change"].is_null(), "{cut}: {v}");
        });
    }
}

#[test]
fn rail_aliases_work_without_history_and_confirm_only_the_current_step() {
    run(|h, a| {
        for (i, validated, station, next) in [
            (0, 0, 0, "检票"),
            (1, 1, 0, "搭乘支线"),
            (2, 1, 1, "换乘干线"),
        ] {
            let t = json!({"turn":i,"status":"playing","remaining":3-i,"id":"00-09","objective":RAIL,
                "legal":["换乘干线","搭乘支线","检票"],"state":{"已检票":validated,"站":station,"目的地":0}});
            set(h, t);
            let v = compare(a, Some(next));
            assert!(v["suggestion"]["explanation"]
                .as_str()
                .unwrap()
                .contains(&format!("第 {}/3 阶段", i + 1)));
            if i == 2 {
                let confirm = json!({"op":"confirm","ticket":v["suggestion"]["ticket"]});
                assert_eq!(a.command(&confirm).unwrap()["queue_state"], "completed");
                assert_eq!(a.command(&confirm), Err("no_suggestion"));
            }
        }
        let d = h.0.borrow();
        let sends: Vec<_> = d
            .calls
            .iter()
            .filter(|(op, _)| op == "queue.submit")
            .collect();
        assert_eq!(sends.len(), 1);
        assert_eq!(
            sends[0].1["steps"],
            json!([{"step_index":0,"method_id":"#40","actor":"player","args":{"choice":"换乘干线"}}])
        );
    });
}

#[test]
fn same_revision_public_prerequisite_loss_invalidates_a_finish_ticket() {
    run(|h, a| {
        set(h, gate(0, None, 1, 1));
        let card = compare(a, Some("交牌"));
        h.0.borrow_mut().view["state_brief"]["trial"]["state"]["铭牌"] = json!(0);
        assert_eq!(
            a.command(&json!({"op":"confirm","ticket":card["suggestion"]["ticket"]})),
            Err("stale_context")
        );
        assert!(h
            .0
            .borrow()
            .calls
            .iter()
            .all(|(op, _)| op != "queue.submit"));
    });
}
