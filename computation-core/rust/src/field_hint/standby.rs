//! Public primary/standby pump rule. Compare a completed prerequisite to the
//! *current* cutoff, not a forecast of the yield of a single operation.
use serde_json::Value;
pub(super) fn pick<'a>(mask: &'a [String], t: &Value, text: &str) -> Option<Option<&'a str>> {
    let (prefix, tail) = text.split_once("吸空，")?;
    let prep = tail.strip_prefix("备用泵须先")?;
    let (prep, warning) = prep.split_once('；')?;
    if warning != "错开备用会损坏叶轮。" {
        return None;
    }
    Some((|| {
        let (limit, rest) = super::constraints::digit(prefix.strip_prefix('第')?)?;
        let (counter, device) = rest.split_once('后')?;
        let flag = prep.strip_prefix('灌')?;
        let state = &t["state"];
        if [flag, counter, device].contains(&"")
            || t["status"] != "playing"
            || t["remaining"].as_u64()? == 0
            || state[device] != 1
            || state["空转"] != 0
            || !(0..limit).contains(&state[counter].as_i64()?)
        {
            return None;
        }
        if mask.len() != 2 {
            return None;
        }
        let refill = mask.iter().find(|a| a.as_str() == prep)?;
        let primary = mask.iter().find(|a| a.strip_prefix('开') == Some(device))?;
        match state[flag].as_u64()? {
            0 => Some(refill.as_str()),
            1 => Some(primary.as_str()),
            _ => None,
        }
    })())
}
#[test]
fn prepared_standby_obeys_public_cutoff() {
    use serde_json::json;
    let t = json!({"status":"playing","remaining":2,"state":{"启动液":1,"前泵":1,"批":2,"空转":0}});
    let m = ["灌启动液".into(), "开前泵".into()];
    let rule = "第三批后前泵吸空，备用泵须先灌启动液；错开备用会损坏叶轮。";
    assert_eq!(pick(&m, &t, rule), Some(Some("开前泵")));
    assert_eq!(pick(&m, &t, &rule.replace("第三", "第二")), Some(None));
    assert_eq!(pick(&m[..1], &t, rule), Some(None));
}

#[test]
fn standby_matches_both_button_names_exactly_in_either_order() {
    use serde_json::json;
    let rule = "第三批后前泵吸空，备用泵须先灌启动液；错开备用会损坏叶轮。";
    let mut t =
        json!({"status":"playing","remaining":2,"state":{"启动液":0,"前泵":1,"批":2,"空转":0}});
    for (buttons, expected) in [
        (["开前泵", "灌启动液"], Some("灌启动液")),
        (["灌启动液", "开前泵"], Some("灌启动液")),
        (["灌启动液", "开前泵二"], None),
        (["灌启动液二", "开前泵"], None),
        (["灌启动液", "关前泵"], None),
    ] {
        assert_eq!(pick(&buttons.map(str::to_owned), &t, rule), Some(expected));
    }
    t["state"]["启动液"] = json!(1);
    assert_eq!(
        pick(&["开前泵".into(), "灌启动液".into()], &t, rule),
        Some(Some("开前泵"))
    );
}
