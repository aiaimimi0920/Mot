use super::*;
use crate::context::Status;
use serde_json::json;

// Exercise the selector including its ordinary first-legal fallback.
fn hint(t: &Value, mask: &[&str]) -> Option<String> {
    let f = Frame {
        epoch: 1,
        rev: 1,
        turn: t["turn"].as_u64().unwrap(),
        status: Status::Playing,
        reason: None,
        legal: mask.iter().map(|s| s.to_string()).collect(),
    };
    select(&f, (&f.legal[0], "first_current_legal_choice"), t).map(|p| p.0.to_owned())
}

#[test]
fn evidence_partner_history_is_not_a_forecast() {
    let t = json!({"turn":1,"remaining":2,"status":"playing",
        "objective":"镜子下一拍复制你上一拍的增量。要让双方在同一拍同时到第五格。",
        "state":{"我":5,"影":2,"上步":3,"本步":3}});
    let mask = ["停步", "迈步"];
    assert_eq!(hint(&t, &mask).as_deref(), Some("停步"));
    for (field, value) in [("暂停", 1), ("方向", -1), ("目标格阻挡", 1)] {
        let mut v = t.clone();
        v["state"][field] = json!(value);
        assert_eq!(hint(&v, &mask), None, "{field}");
    }
    let mut v = t;
    v["objective"] = json!("镜子上一拍前进了三格。要让双方在同一拍同时到第五格。");
    assert_eq!(hint(&v, &mask), None);
}

#[test]
fn evidence_secure_only_at_the_declared_wind_test() {
    let mut t = json!({"objective":"第三拍风向变，第五拍风压测试。转篷须先松绳，测试时还须重新拉紧。",
        "turn":4,"remaining":1,"status":"playing","state":{"朝向":0,"风向":0,"绳紧":0,"破损":0}});
    let mask = ["调向", "拉紧"];
    assert_eq!(hint(&t, &mask).as_deref(), Some("拉紧"));
    assert_eq!(hint(&t, &mask[..1]), None);
    for (key, val) in [
        ("绳紧", json!(1)),
        ("朝向", json!(1)),
        ("风向", Value::Null),
    ] {
        let mut v = t.clone();
        v["state"][key] = val;
        assert_eq!(hint(&v, &mask), None);
    }
    t["turn"] = json!(3);
    assert_ne!(hint(&t, &mask).as_deref(), Some("拉紧"));
}

#[test]
fn reserve_one_turn_for_the_return_marker_only_when_due() {
    let rule = "第四拍塌方把你送回最近的营标；需在七拍内到里程五。";
    let t = json!({"objective":rule,"turn":3,"remaining":4,"status":"playing","state":{"营标":0,"里程":3}});
    let mask = ["前进", "立标"];
    assert_eq!(hint(&t, &mask).as_deref(), Some("立标"));
    for (key, val) in [
        ("objective", json!(rule.replace("第四拍", "第六拍"))),
        ("objective", json!(rule.replace("第四拍", "某一拍"))),
        ("state", json!({"营标":3,"里程":3})),
        ("state", json!({"里程":3})),
        ("remaining", json!(1)), // disagrees with the displayed total
    ] {
        let mut variant = t.clone();
        variant[key] = val;
        assert_ne!(hint(&variant, &mask).as_deref(), Some("立标"));
    }
    assert_ne!(hint(&t, &mask[..1]).as_deref(), Some("立标"));
}
