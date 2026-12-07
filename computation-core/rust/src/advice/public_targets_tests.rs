use super::*;
use crate::context::Status;

fn frame(turn: u64, actions: &[&str]) -> Frame {
    Frame {
        epoch: 4,
        rev: turn + 1,
        turn,
        status: Status::Playing,
        reason: None,
        legal: actions.iter().map(|s| s.to_string()).collect(),
    }
}
fn pick(f: &Frame, t: &Value, signal: &Signal) -> Option<String> {
    choose(&Round::default(), f, Some(t), signal).map(|a| a.choice)
}

#[test]
fn recovering_a_needed_coproduct_is_not_the_same_as_discarding_it() {
    let rule = "样品需三格冷量，暖床需四格热量。共享热泵制冷会把热转入暖床舱，单独排热则丢失。";
    let t =
        json!({"status":"playing","remaining":2,"objective":rule,"state":{"供电":1,"冷":2,"热":0}});
    let ask = |t: &Value, mask: &[&str]| pick(&frame(1, mask), t, &Signal::default());
    let mask = ["排热制冷", "热交换", "电热"];
    assert_eq!(ask(&t, &mask).as_deref(), Some("热交换"));
    for (field, val) in [
        ("冷", json!(3)),
        ("热", json!(4)),
        ("供电", json!(0)),
        ("冷", Value::Null),
    ] {
        let mut u = t.clone();
        u["state"][field] = val;
        assert_eq!(ask(&u, &mask), None);
    }
    let mut u = t.clone();
    u["objective"] = json!(rule.replace("暖床舱", "弃料舱"));
    assert_eq!(ask(&u, &mask), None);
    assert_eq!(ask(&t, &["排热制冷", "电热"]), None);
}

#[test]
fn split_only_when_public_recipe_still_needs_that_batch() {
    let rule = "木板可切两条或一面。木架需要一个面和两个条。";
    let t = json!({"status":"playing","remaining":2,"objective":rule,"state":{"木板":1,"条":0,"面":1,"木架":0}});
    let ask = |t: &Value, mask: &[&str]| pick(&frame(1, mask), t, &Signal::default());
    let mask = ["包边", "对切"];
    assert_eq!(ask(&t, &mask).as_deref(), Some("对切"));
    assert_eq!(ask(&t, &["对切", "包边"]).as_deref(), Some("对切"));
    for (field, val) in [
        ("条", json!(1)),
        ("条", json!(2)),
        ("木板", json!(0)),
        ("面", Value::Null),
        ("木架", json!(1)),
    ] {
        let mut u = t.clone();
        u["state"][field] = val;
        assert_eq!(ask(&u, &mask), None);
    }
    assert_eq!(ask(&t, &["包边", "不要对切"]), None);
    let mut u = t.clone();
    u["remaining"] = json!(1);
    assert_eq!(ask(&u, &mask), None);
}
#[test]
fn bounded_buffer_uses_public_capacity_and_named_direction() {
    for (vessel, tool, unit) in [("池", "泵", "桶"), ("仓", "闸", "袋")] {
        let input = format!("进{tool}");
        let output = format!("排{tool}");
        let source = format!("上{vessel}");
        let dest = format!("末{vessel}");
        let rule = format!(
            "上游有四{unit}，缓冲{vessel}只容三{unit}。交替进排{tool}把四{unit}送入{dest}。"
        );
        let mut t = json!({"state":{"缓冲":3,source.clone():1,dest:0},"objective":rule,"status":"playing","remaining":4});
        let ask = |t: &Value, mask: &[&str]| pick(&frame(2, mask), t, &Signal::default());
        assert_eq!(ask(&t, &[&input, &output]), Some(output.clone()));
        assert_eq!(ask(&t, &[]), None);
        assert_eq!(ask(&t, &[&input, "不要排闸", "排泵并提交"]), None);
        let mut hostile = t.clone();
        hostile["objective"] = json!(format!("不要按此规则：{rule}"));
        assert_eq!(ask(&hostile, &[&input, &output]), None);
        for n in [Value::Null, json!("满"), json!(-1), json!(5)] {
            t["state"]["缓冲"] = n;
            assert_eq!(ask(&t, &[&input, &output]), None);
        }
        t["state"]["缓冲"] = json!(0);
        t["state"][&source] = json!(4);
        assert_eq!(ask(&t, &[&output, &input]), Some(input.clone()));
        assert_eq!(ask(&t, &[&output]), None);
        // Same readings, but one space remains. Draining isn't mandatory.
        t["state"]["缓冲"] = json!(2);
        t["state"][&source] = json!(2);
        assert_eq!(ask(&t, &[&output]), Some(output));
    }
}
#[test]
fn bounded_choice_requires_more_than_menu_order_or_a_matching_name() {
    let s = Signal::default();
    let mut t = json!({"objective":"库存至少保留两份。","remaining":2,"state":{"库存":4}});
    for rule in ["库存至少保留两份。", "容器最多承载3份。"] {
        t["objective"] = json!(rule);
        for actions in [["甲", "乙"], ["乙", "甲"], ["用库存", "乙"]] {
            let f = frame(1, &actions);
            assert_eq!(pick(&f, &t, &s), None);
            assert!(field_hint::select(&f, (&f.legal[0], "newly_available_choice"), &t).is_none());
        }
    }
    // With explicit amount, direction, stocks and time the existing planner
    // can justify an edge, independently of where the button appears.
    t = json!({"objective":"左右仓库存为六和零。小车每次从左仓最多运两箱，实现两仓均衡。",
        "remaining":1,"state":{"左":4,"右":2}});
    for actions in [["运二", "运一"], ["运一", "运二"]] {
        assert_eq!(pick(&frame(1, &actions), &t, &s).as_deref(), Some("运一"));
    }
    t["state"]["右"] = Value::Null;
    assert_eq!(pick(&frame(1, &["运二", "运一"]), &t, &s), None);
}
#[test]
fn exact_load_uses_declared_target() {
    let mut f = frame(2, &["系砝码", "放索"]);
    let rule = "带邮袋滑到山下，挂重恰好四格时制动有效。";
    let mut t = json!({"objective":rule,"status":"playing","remaining":3,"state":{"挂重":4,"高度":1,"失控":0,"邮袋":1}});
    let s = Signal::default();
    assert_eq!(pick(&f, &t, &s).as_deref(), Some("放索"));
    t["objective"] = json!(rule.replace('四', "五"));
    assert_eq!(pick(&f, &t, &s).as_deref(), Some("系砝码"));
    t["objective"] = json!(rule.replace('四', "三"));
    assert_eq!(pick(&f, &t, &s), None);
    t["objective"] = json!(rule);
    f.legal.pop();
    assert_eq!(pick(&f, &t, &s), None);
    f.legal.push("放索".into());
    t["state"]["邮袋"] = Value::Null;
    assert_eq!(pick(&f, &t, &s), None);
    t["state"]["邮袋"] = json!(1);
    t["state"]["高度"] = json!(0);
    assert_eq!(pick(&f, &t, &s), None);
}

#[test]
fn different_gate_needs_observed_crossing_and_unique_legal_colour() {
    for (first, other) in [("蓝", "白"), ("白", "蓝")] {
        let rule = format!("{first}子只能穿{first}门，换色会消耗本轮，穿过两道异色门到终点。");
        let gate = format!("穿{first}门");
        let mut s = Signal::default();
        let prior = frame(3, &[&gate, "换蓝", "换白"]);
        let mut t =
            json!({"objective":rule,"status":"playing","remaining":3,"state":{"格":0,"色":7}});
        s.observe(&prior, &t);
        let mut f = frame(4, &["换蓝", "换白"]);
        t["state"]["格"] = json!(1);
        t["remaining"] = json!(2);
        s.observe(&f, &t);
        assert_eq!(pick(&f, &t, &s), Some(format!("换{other}")));
        assert_eq!(pick(&f, &t, &Signal::default()), None);
        t["objective"] = json!(rule.replace("异色门", "同色门"));
        assert_eq!(pick(&f, &t, &s), None);
        t["objective"] = json!(rule);
        f.legal.retain(|x| x != &format!("换{other}"));
        assert_eq!(pick(&f, &t, &s), None);
        f.legal.push(format!("换{other}"));
        t["state"]["色"] = Value::Null;
        assert_eq!(pick(&f, &t, &s), None);
    }
}
