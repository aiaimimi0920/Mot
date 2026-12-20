//! Two small public process models. Only the first action is offered; later
//! transitions are hypothetical and must be projected again on a fresh turn.
use super::constraints::digit;
use serde_json::Value;
mod appointment;
pub(super) mod approach;
pub(super) mod estimate;
mod interlock;
pub(super) mod pair;
pub(super) mod priority;
pub(super) mod retrieval;
mod search;

type Basis = (&'static str, i64);
type Step = (&'static str, Basis);
const HORIZON: i64 = 12;

fn number<'a>(text: &'a str, before: &str, after: &str) -> Option<(i64, &'a str)> {
    let (n, tail) = digit(text.strip_prefix(before)?)?;
    Some((n, tail.strip_prefix(after)?))
}
fn meter(t: &Value, key: &str) -> Option<i64> {
    t["state"][key].as_i64().filter(|n| (0..=999).contains(n))
}
pub(super) fn decide<'a>(legal: &'a [String], t: &Value) -> Option<Option<(&'a str, Basis)>> {
    let text = t["objective"].as_str()?;
    let step = if text.starts_with("醒发时长") || text.starts_with("开栏后") {
        budget(t).and_then(|time| window(t, text, time))
    } else if text.starts_with("发电机给电池") {
        // First-edge permissions are applied inside the search, too.
        budget(t).and_then(|time| photographs(t, text, time, legal))
    } else if let Some(result) = appointment::plan(t, text, legal) {
        result
    } else if let Some(result) = interlock::plan(t, text, legal) {
        result
    } else if let Some(result) = pair::plan(t, text, legal) {
        result
    } else {
        return None;
    };
    Some(step.and_then(|(name, b)| {
        legal
            .iter()
            .find(|s| s.as_str() == name)
            .map(|s| (s.as_str(), b))
    }))
}
fn budget(t: &Value) -> Option<i64> {
    t["remaining"]
        .as_i64()
        .filter(|n| *n > 0)
        .map(|n| n.min(HORIZON))
}
fn window(t: &Value, text: &str, time: i64) -> Option<Step> {
    let (progress, started, rate, target, limit, actions, label) = if text.starts_with("醒发时长")
    {
        let (goal, tail) = number(
            text,
            "醒发时长恰为",
            "时入炉；等待过久会变酸，未和面不计发酵。",
        )?;
        if !tail.is_empty() || meter(t, "面包")? != 0 {
            return None;
        }
        (
            meter(t, "发酵")?,
            meter(t, "面团")?,
            1,
            goal,
            time,
            ["和面", "静置", "入炉"],
            "发酵",
        )
    } else {
        let (rate, tail) = number(text, "开栏后每拍进", "只。")?;
        let (goal, tail) = number(tail, "", "只到齐即关门，第")?;
        let (deadline, tail) = number(tail, "", "拍起未关门会走失。")?;
        if !tail.is_empty() || meter(t, "走失")? != 0 {
            return None;
        }
        let left = deadline - t["turn"].as_i64().filter(|n| (0..=999).contains(n))?;
        (
            meter(t, "入栏")?,
            meter(t, "栏门")?,
            rate,
            goal,
            time.min(left),
            ["开门", "驱赶", "关门"],
            "入栏",
        )
    };
    // Starting the process accounts for the first tick. The finishing action
    // costs a separate turn; exact windows cannot be recovered after overshoot.
    let gap = target - progress;
    if target == 0
        || rate == 0
        || gap < 0
        || gap % rate != 0
        || gap / rate + 1 > limit
        || started > 1
        || (started == 0 && (progress != 0 || gap == 0))
    {
        return None;
    }
    let i = if gap == 0 {
        2
    } else if started == 0 {
        0
    } else {
        1
    };
    Some((actions[i], (label, progress)))
}

fn photographs(t: &Value, text: &str, time: i64, legal: &[String]) -> Option<Step> {
    let (gain, tail) = number(text, "发电机给电池充", "格但振动延续")?;
    let (delay, tail) = number(tail, "", "拍，观测必须安静并消耗")?;
    let (cost, tail) = number(tail, "", "格电。要拍")?;
    let (goal, tail) = number(tail, "", "张。")?;
    // The legacy brief assumes charging only in quiet; do not extrapolate
    // repeatable charging from buttons or meter readings alone.
    let reset_while_noisy = match tail {
        "" => false,
        "可连续发电；每次发电都会重新计时。" => true,
        _ => return None,
    };
    let start = (meter(t, "电")?, meter(t, "噪声")?, goal - meter(t, "照片")?);
    if gain == 0 || cost == 0 || start.2 <= 0 || start.1 > delay {
        return None;
    }
    // Breadth first: minimize turns, prefer work to charging when equally
    // feasible. No idle self-loop or charge beyond the unfinished workload.
    let (power, noise, left) = start;
    let shortage = (cost * left - power).max(0);
    // Each missing charge costs a turn. If any charge is needed, at
    // least its final cooldown must elapse before the last photograph.
    // Charge resets may overlap other cooldowns, so do not sum them here.
    let charges = (shortage + gain - 1) / gain;
    let quiet_turns = if charges > 0 { delay } else { noise };
    if left + charges + quiet_turns > time {
        return None;
    }
    // With enough power, charge edges are disabled and shooting keeps
    // power sufficient. Waiting out current noise and then shooting is
    // the only route; decide() still checks the current legal mask.
    if charges == 0 {
        return Some(if noise > 0 {
            ("静候", ("噪声", noise))
        } else {
            ("拍摄", ("电", power))
        });
    }
    let route = search::shortest(
        start,
        time,
        legal,
        |s| s.2 == 0,
        |(power, noise, left)| {
            [
                (noise == 0 && power >= cost).then_some(("拍摄", (power - cost, 0, left - 1))),
                (noise > 0).then_some(("静候", (power, noise - 1, left))),
                ((noise == 0 || reset_while_noisy) && power < cost * left)
                    .then_some(("发电", (power + gain, delay, left))),
            ]
            .into_iter()
            .flatten()
        },
    )?;
    let basis = if route.first == "静候" {
        ("噪声", start.1)
    } else {
        ("电", start.0)
    };
    Some((route.first, basis))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn hint(t: &Value, mask: &[&str]) -> Option<String> {
        decide(&mask.iter().map(|s| s.to_string()).collect::<Vec<_>>(), t)
            .unwrap()
            .map(|p| p.0.to_owned())
    }
    #[test]
    fn wait_window_depends_on_threshold_rate_and_deadline() {
        let mut t = json!({"id":"invented","title":"其他试炼","objective":"开栏后每拍进两只。四只到齐即关门，第四拍起未关门会走失。",
            "state":{"入栏":2,"栏门":1,"走失":0},"turn":2,"remaining":2});
        let mask = ["关门", "驱赶"];
        assert_eq!(hint(&t, &mask).as_deref(), Some("驱赶"));
        t["objective"] = json!("开栏后每拍进两只。两只到齐即关门，第四拍起未关门会走失。");
        assert_eq!(hint(&t, &mask).as_deref(), Some("关门"));
        assert!(hint(&t, &["驱赶"]).is_none());
        t["objective"] = json!("开栏后每拍进两只。三只到齐即关门，第四拍起未关门会走失。");
        assert!(hint(&t, &mask).is_none()); // exact count skipped
        t["objective"] = json!("开栏后每拍进两只。四只到齐即关门，第三拍起未关门会走失。");
        assert!(hint(&t, &mask).is_none()); // nominal turns remain, but too late to close
    }
    #[test]
    fn reserve_charge_and_quiet_turns_before_offering_work() {
        let mut t = json!({"id":"invented","title":"无关名称","objective":"发电机给电池充三格但振动延续两拍，观测必须安静并消耗两格电。要拍两张。",
            "state":{"电":1,"噪声":0,"照片":0},"remaining":4});
        let mask = ["拍摄", "静候", "发电"];
        assert!(hint(&t, &mask).is_none()); // charge + 2 quiet turns + 2 photos
        t["remaining"] = json!(5);
        assert_eq!(hint(&t, &mask).as_deref(), Some("发电"));
        t["state"]["噪声"] = json!(2);
        t["state"]["电"] = json!(4);
        assert_eq!(hint(&t, &mask).as_deref(), Some("静候"));
        assert!(hint(&t, &["发电", "拍摄"]).is_none());
        t["remaining"] = json!(3);
        assert!(hint(&t, &mask).is_none());
        t["remaining"] = json!(4);
        assert_eq!(hint(&t, &mask).as_deref(), Some("静候"));
        t["remaining"] = json!(5);
        t["state"]["噪声"] = json!(0);
        assert!(hint(&t, &["发电", "静候"]).is_none());
        assert_eq!(hint(&t, &mask).as_deref(), Some("拍摄"));
        t["objective"] =
            json!("发电机给电池充三格但振动延续两拍，观测必须安静并消耗四格电。要拍两张。");
        assert!(hint(&t, &mask).is_none()); // one photo affordable; completion is not
        t["state"]["照片"] = json!(1);
        assert_eq!(hint(&t, &mask).as_deref(), Some("拍摄"));
        t["state"]["电"] = Value::Null;
        assert!(hint(&t, &mask).is_none());
    }
}
