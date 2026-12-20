use crate::context::{Frame, Status};
use crate::field_hint::select;
use serde_json::{json, Value};

// Include the real menu fallback: a declined comparison must suppress it,
// even if only one button remains or a different button just unlocked.
fn check(t: &Value, actions: &[&str], want: Option<&str>) {
    let mut f = Frame {
        epoch: 1,
        rev: 5,
        turn: t["turn"].as_u64().unwrap_or(0),
        status: Status::Playing,
        reason: None,
        legal: actions.iter().map(|s| s.to_string()).collect(),
    };
    for fallback in ["first_current_legal_choice", "newly_available_choice"] {
        let ask = |v: &Value| select(&f, (&f.legal[0], fallback), v).map(|p| p.0);
        assert_eq!(ask(t), want, "{t}");
        if want.is_some() {
            for (key, value) in [
                ("status", json!("lost")),
                ("remaining", json!(0)),
                ("remaining", json!(u64::MAX)),
                (
                    "objective",
                    json!(format!("不要采用：{}", t["objective"].as_str().unwrap())),
                ),
            ] {
                let mut v = t.clone();
                v[key] = value;
                assert_eq!(ask(&v), None, "{v}");
            }
        }
        f.legal.reverse();
    }
    if let Some(name) = want {
        f.legal.retain(|a| a != name);
        assert!(select(&f, (&f.legal[0], "newly_available_choice"), t).is_none());
    }
}

#[test]
fn kiln_compares_current_heat_before_decay_and_budgets_for_reheating() {
    let mask = ["停工", "烧壶", "添煤"];
    let rule = "炉火每拍下降两格，温度至少三才能烧出一壶。用三块煤烧四壶。";
    let mut t = json!({"status":"playing","remaining":3,"objective":rule,
        "state":{"煤":1,"火":3,"壶":2}});
    check(&t, &mask, Some("烧壶"));
    t["objective"] = json!(rule.replace("至少三", "至少四"));
    check(&t, &mask, Some("添煤"));
    t["remaining"] = json!(2);
    check(&t, &mask, None);
    t["objective"] = json!(rule);
    check(&t, &mask, None); // two jobs but only one hot beat
    t["state"]["火"] = json!(5);
    t["state"]["煤"] = json!(0);
    check(&t, &mask, Some("烧壶"));
    t["objective"] = json!(rule.replace("下降两", "下降三"));
    check(&t, &mask, None);
    t["state"]["壶"] = json!(3);
    check(&t, &mask, Some("烧壶"));
    t["state"]["壶"] = json!(4);
    check(&t, &mask, None);
}

#[test]
fn strict_floor_applies_even_after_the_last_board() {
    let mask = ["焊接", "添燃料"];
    let rule = "维持舱温高于一的同时完成三块电路板焊接，每回合散两格热。";
    let mut t = json!({"status":"playing","remaining":3,"objective":rule,
        "state":{"热":5,"板":1}});
    check(&t, &mask, Some("添燃料"));
    t["remaining"] = json!(2);
    check(&t, &mask, None);
    t["state"]["板"] = json!(2);
    check(&t, &mask, Some("焊接"));
    for heat in [json!(-1), json!(1), json!(1.5), json!(1000), Value::Null] {
        t["state"]["热"] = heat;
        check(&t, &mask, None);
    }
}

#[test]
fn sufficient_water_is_not_an_estimate_of_irrigation_yield() {
    let mask = ["灌溉", "养护"];
    let mut t = json!({"status":"playing","remaining":2,"state":{"水":0,"烂根":0},
        "objective":"潮土内幼苗每回合生长并消耗两水。水位超过四则烂根。"});
    for (water, expected) in [
        (0, Some("灌溉")),
        (1, None),
        (2, Some("养护")),
        (4, Some("养护")),
        (5, None),
    ] {
        t["state"]["水"] = json!(water);
        check(&t, &mask, expected);
    }
    t["state"]["水"] = json!(2);
    t["state"]["烂根"] = Value::Null;
    check(&t, &mask, None);
}

#[test]
fn reserve_compares_only_outstanding_demand_and_does_not_time_the_season() {
    let mask = ["捕捞", "放养"];
    let rule = "每条亲鱼在繁殖季末产两尾幼鱼；捕足四尾，至少留三尾鱼种。";
    let mut t =
        json!({"status":"playing","remaining":2,"objective":rule,"state":{"鱼":3,"捕获":2}});
    check(&t, &mask, Some("放养"));
    t["remaining"] = json!(1);
    check(&t, &mask, None);
    t["state"]["鱼"] = json!(4);
    check(&t, &mask, None);
    t["state"]["捕获"] = json!(3);
    check(&t, &mask, Some("捕捞"));
    t["objective"] = json!(rule.replace("留三", "留四"));
    check(&t, &mask, None);
    t["remaining"] = json!(3);
    check(&t, &mask, Some("放养"));
    t["state"]["捕获"] = json!(4);
    check(&t, &mask, None);
}

#[test]
fn movement_reserves_a_separate_mark_and_does_not_extrapolate_displacement() {
    let mask = ["冻结", "标定", "牵引"];
    let mut t = json!({"status":"playing","remaining":2,"state":{"冰":0,"格":2,"已标":0},
        "objective":"在石像移过终点前把它定在第三格；牵引先移动，冻结只维持本回合。"});
    check(&t, &mask, Some("牵引"));
    t["remaining"] = json!(1);
    check(&t, &mask, None);
    t["state"]["格"] = json!(3);
    check(&t, &mask, Some("标定"));
    t["state"]["格"] = json!(4);
    check(&t, &mask, None);
}

#[test]
fn peak_checks_event_time_and_combined_level_not_rise_alone() {
    let mask = ["巡视", "垒堤"];
    let rule = "第四拍洪峰使水位增加两，围堤高度不足会溢流，熬过峰值再开泄洪口。";
    let mut t = json!({"status":"playing","turn":3,"remaining":2,"objective":rule,
        "state":{"堤":3,"水位":2,"排洪":0,"漫堤":0}});
    check(&t, &mask, Some("垒堤"));
    for turn in [2, 4, u64::MAX] {
        t["turn"] = json!(turn);
        check(&t, &mask, None);
    }
    t["turn"] = json!(3);
    t["objective"] = json!(rule.replace("第四拍", "第四十拍"));
    check(&t, &mask, None);
    t["objective"] = json!(rule.replace("增加两", "增加一"));
    check(&t, &mask, None);
}

#[test]
fn departure_waits_for_both_quotas_and_observed_weight() {
    let mask = ["发车", "装冷箱", "装干箱"];
    let rule = "货车最多承重五；码头需要一干箱和两冷箱，发车后不能补装。";
    let mut t = json!({"status":"playing","remaining":4,"objective":rule,
        "state":{"发车":0,"重量":0,"干箱":0,"冷箱":0}});
    check(&t, &mask, Some("装干箱"));
    check(&t, &["装干箱", "发车"], None);
    t["remaining"] = json!(3);
    check(&t, &mask, None);
    t["state"]["干箱"] = json!(1);
    t["state"]["重量"] = json!(2);
    check(&t, &mask, Some("装冷箱"));
    t["remaining"] = json!(1);
    check(&t, &mask, None);
    t["state"]["冷箱"] = json!(2);
    t["state"]["重量"] = json!(5);
    check(&t, &mask, Some("发车"));
    t["remaining"] = json!(2);
    t["state"]["冷箱"] = json!(1);
    check(&t, &mask, None);
    t["state"]["重量"] = Value::Null;
    check(&t, &mask, None);
}

#[test]
fn must_keep_depends_on_named_item_and_consistent_counts() {
    let mask = ["存卷轴", "存图册", "存残片"];
    let rule = "展柜可带六重量。保护图册并保存至少三种展品。";
    let mut t = json!({"status":"playing","remaining":2,"objective":rule,
        "state":{"重量":2,"种类":1,"图册":0,"残片":1,"卷轴":0}});
    check(&t, &mask, Some("存图册"));
    t["objective"] = json!(rule.replace("图册", "卷轴"));
    check(&t, &mask, Some("存卷轴"));
    t["objective"] = json!(rule.replace("图册", "残片"));
    check(&t, &mask, None);
    t["objective"] = json!(rule);
    for (field, bad) in [
        ("图册", Value::Null),
        ("种类", json!(2)),
        ("重量", json!(6)),
        ("卷轴", json!(2)),
    ] {
        let mut v = t.clone();
        v["state"][field] = bad;
        check(&v, &mask, None);
    }
}
