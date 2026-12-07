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
        let start = format!("开{device}");
        if mask.len() != 2 || !mask.iter().any(|a| a == prep) {
            return None;
        }
        let primary = mask.iter().find(|a| **a == start)?;
        match state[flag].as_u64()? {
            0 => mask.iter().find(|a| *a == prep).map(String::as_str),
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
