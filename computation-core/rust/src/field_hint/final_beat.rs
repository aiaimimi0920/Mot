//! At the last beat, prefer a directly stated finishing condition to a guessed move.
use super::constraints::digit;
use serde_json::Value;

pub(super) fn choose<'a>(
    legal: &'a [String],
    trial: &Value,
    text: &str,
) -> Option<(&'a str, &'static str, (&'static str, i64))> {
    let state = &trial["state"];
    let (move_name, reason, reading) = if let Some(floor) = text
        .strip_prefix("升降台每拍更高一层，二楼搭台，")
        .and_then(digit)
        .filter(|(_, tail)| *tail == "楼下台。不能跨层瞬移。")
        .map(|(floor, _)| floor)
    {
        if state["层"].as_i64()? != floor || state["在台"] != 1 || state["出站"] != 0 {
            return None;
        }
        ("下台", "public_final_floor", ("层", floor))
    } else if text == "两座封印各需一次脉冲，施放后必须用一个回合冷却。" {
        if state["冷却"] != 0 {
            return None;
        }
        match (state["甲印"].as_i64()?, state["乙印"].as_i64()?) {
            (1, 0) => ("脉冲甲", "public_final_mark", ("甲印", 1)),
            (0, 1) => ("脉冲乙", "public_final_mark", ("乙印", 1)),
            _ => return None,
        }
    } else if let Some(need) = text
        .strip_prefix("第三拍有阵雨，摊开的叶片收集三水；之前可手工收露，成药需")
        .and_then(digit)
        .filter(|(n, tail)| *n > 0 && *tail == "水。")
        .map(|(need, _)| need)
    {
        let water = state["水"].as_i64()?;
        if !(need..=999).contains(&water) || state["药"] != 0 {
            return None;
        }
        ("调药", "public_final_medicine", ("水", water))
    } else if text == "仓库装货发往门店，门店卸空后必须返还同一个周转箱。"
        && state["交货"] == 1
        && state["载货"] == 0
        && state["位置"] == 1
    {
        ("回仓", "public_final_return", ("载货", 0))
    } else {
        return None;
    };
    Some((
        legal.iter().find(|name| *name == move_name)?,
        reason,
        reading,
    ))
}

#[cfg(test)]
mod tests {
    use super::choose;
    use serde_json::json;

    #[test]
    fn return_hint_requires_the_empty_box_to_still_be_at_the_store() {
        let text = "仓库装货发往门店，门店卸空后必须返还同一个周转箱。";
        let stale_menu = ["回仓".to_owned()];
        let mut frame = json!({"state":{"交货":1,"载货":0,"位置":1}});
        assert_eq!(choose(&stale_menu, &frame, text).map(|p| p.0), Some("回仓"));
        for position in [json!(0), json!(2), json!(null)] {
            frame["state"]["位置"] = position;
            assert!(choose(&stale_menu, &frame, text).is_none());
        }
    }

    #[test]
    fn terminal_hints_follow_public_readings_and_current_menu() {
        let text = "两座封印各需一次脉冲，施放后必须用一个回合冷却。";
        let legal = ["冷却", "脉冲乙", "脉冲甲"].map(str::to_owned);
        for (first, second, cooldown, expected) in [
            (1, 0, 0, Some("脉冲甲")),
            (0, 1, 0, Some("脉冲乙")),
            (1, 1, 0, None),
            (1, 0, 1, None),
        ] {
            let current = json!({"state":{"甲印":first,"乙印":second,"冷却":cooldown}});
            assert_eq!(choose(&legal, &current, text).map(|plan| plan.0), expected);
            assert!(choose(&legal[..1], &current, text).is_none());
        }
        let missing = json!({"state":{"甲印":1, "冷却":0}});
        assert!(choose(&legal, &missing, text).is_none());
    }
}
