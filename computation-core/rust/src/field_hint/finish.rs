//! A finishing predicate is not an effect model. Recognizing a completed
//! recipe gives no license to invent the dose of an ingredient.
use super::constraints::digit;
use serde_json::Value;
type Hint<'a> = (&'a str, &'static str, Option<(&'static str, i64)>);
fn count<'a>(s: &'a str, prefix: &str, suffix: &str) -> Option<(i64, &'a str)> {
    let (n, tail) = digit(s.strip_prefix(prefix)?)?;
    Some((n, tail.strip_prefix(suffix)?))
}
pub(super) fn order(text: &str) -> Option<(i64, i64)> {
    let (water, s) = count(text, "染料浓度是色素与水的比例，订单需要", "份水配")?;
    let (pigment, s) = count(s, "", "份色素。")?;
    (s.is_empty() && water > 0 && pigment > 0).then_some((water, pigment))
}
pub(super) fn missing_dose(t: &Value, text: &str) -> bool {
    let state = &t["state"];
    let Some((water, pigment)) = order(text) else {
        return false;
    };
    let (Some(w), Some(p)) = (state["水"].as_i64(), state["色素"].as_i64()) else {
        return false;
    };
    state["封缸"] == 0
        && (0..=water).contains(&w)
        && (0..=pigment).contains(&p)
        && (w, p) != (water, pigment)
}
pub(super) fn excess_dose(t: &Value, text: &str) -> Option<String> {
    let (water, pigment) = order(text)?;
    let state = &t["state"];
    let w = state["水"].as_i64().filter(|n| (0..=999).contains(n))?;
    let p = state["色素"].as_i64().filter(|n| (0..=999).contains(n))?;
    if state["封缸"] != 0 || (w <= water && p <= pigment) {
        return None;
    }
    use std::{cmp::Ordering, fmt::Write};
    let mut message = String::with_capacity(128);
    let _ = write!(message, "订单需要 {water} 份水、{pigment} 份色素。");
    for (label, actual, target) in [("水", w, water), ("色素", p, pigment)] {
        let _ = match actual.cmp(&target) {
            Ordering::Greater => write!(message, "{label}多了 {} 份，", actual - target),
            Ordering::Less => write!(message, "{label}还差 {} 份，", target - actual),
            Ordering::Equal => write!(message, "{label}刚好，"),
        };
    }
    message.push_str("先别封缸。");
    Some(message)
}
pub(super) fn select<'a>(mask: &'a [String], t: &Value, text: &str) -> Option<Option<Hint<'a>>> {
    if !["大桶", "交棒区", "染料浓度"]
        .iter()
        .any(|p| text.starts_with(p))
    {
        return None;
    }
    Some((|| {
        let gauge = |label: &str| t["state"][label].as_i64().filter(|n| (0..=999).contains(n));
        let turns = t["remaining"].as_u64()?;
        if turns == 0 {
            return None;
        }
        let (choice, label, n, ready) = if text.starts_with("交棒区") {
            let (low, s) = count(text, "交棒区在距离", "至")?;
            let (high, s) = count(s, "", "；冲过交棒区即失格。")?;
            let pos = gauge("距离")?;
            if !s.is_empty() || gauge("棒")? != 1 || !(low..=high).contains(&pos) {
                return None;
            }
            ("交棒", "距离", pos, true)
        } else if text.starts_with("大桶") {
            let (big, s) = count(text, "大桶", "升，小桶")?;
            let (small, s) = count(s, "", "升；小桶装满后不可再舀。留")?;
            let (goal, s) = count(s, "", "升在大桶并封桶。")?;
            let (v, w) = (gauge("大桶")?, gauge("小桶")?);
            if !s.is_empty()
                || small == 0
                || goal > big
                || v > big
                || w > small
                || gauge("封条")? != 0
            {
                return None;
            }
            if v == goal {
                ("封桶", "大桶", v, true)
            }
            // A one-litre receiver and integer litres make the transfer
            // quantity unambiguous. Do not extrapolate arbitrary scoop sizes.
            else if small == 1 && w == 0 && v == goal + 1 && turns >= 2 {
                ("舀水", "大桶", v, false)
            } else if v < big
                && ((goal == big && turns >= 2)
                    || (small == 1 && w == 0 && big == goal + 1 && turns >= 3))
            {
                ("灌满", "大桶", v, false)
            } else {
                return None;
            }
        } else {
            let (water, pigment) = order(text)?;
            if gauge("封缸")? != 0 || gauge("水")? != water || gauge("色素")? != pigment {
                return None;
            }
            ("封缸", "色素", pigment, true)
        };
        Some((
            mask.iter().find(|a| a.as_str() == choice)?.as_str(),
            if ready {
                "public_finish"
            } else {
                "public_fill"
            },
            Some((label, n)),
        ))
    })())
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn ask(text: &str, state: Value, mask: &[&str], time: u64) -> Option<String> {
        select(
            &mask.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            &json!({"state":state,"remaining":time}),
            text,
        )
        .unwrap()
        .map(|a| a.0.to_owned())
    }
    #[test]
    fn target_not_title_or_first_button_controls_handoff() {
        let state = json!({"距离":4,"棒":1});
        for (text, ok) in [
            ("交棒区在距离三至四；冲过交棒区即失格。", true),
            ("交棒区在距离二至三；冲过交棒区即失格。", false),
        ] {
            assert_eq!(ask(text, state.clone(), &["小步", "交棒"], 1).is_some(), ok);
            assert!(ask(text, state.clone(), &["小步"], 1).is_none());
        }
    }
    #[test]
    fn exact_amount_changes_choice_or_requires_unpublished_effect() {
        let rule = "大桶五升，小桶一升；小桶装满后不可再舀。留四升在大桶并封桶。";
        let s = json!({"大桶":5,"小桶":0,"封条":0});
        let mask = ["封桶", "灌满", "舀水"];
        assert_eq!(ask(rule, s.clone(), &mask, 2).as_deref(), Some("舀水"));
        assert!(ask(rule, s.clone(), &mask, 1).is_none());
        assert_eq!(
            ask(&rule.replace("留四", "留五"), s.clone(), &mask, 1).as_deref(),
            Some("封桶")
        );
        assert!(ask(&rule.replace("小桶一", "小桶三"), s, &mask, 3).is_none());
    }
    #[test]
    fn excess_recipe_keeps_the_exact_message_for_mixed_readings() {
        let rule = "染料浓度是色素与水的比例，订单需要三份水配四份色素。";
        for (water, pigment, expected) in [
            (5, 2, "水多了 2 份，色素还差 2 份"),
            (3, 5, "水刚好，色素多了 1 份"),
            (5, 6, "水多了 2 份，色素多了 2 份"),
        ] {
            let frame = json!({"state":{"水":water,"色素":pigment,"封缸":0}});
            assert_eq!(
                excess_dose(&frame, rule),
                Some(format!("订单需要 3 份水、4 份色素。{expected}，先别封缸。"))
            );
        }
    }

    #[test]
    fn exact_recipe_does_not_imply_a_button_dose() {
        let rule = "染料浓度是色素与水的比例，订单需要三份水配四份色素。";
        let mask = ["浓浆", "底液", "封缸"];
        assert_eq!(
            ask(rule, json!({"水":3,"色素":4,"封缸":0}), &mask, 1).as_deref(),
            Some("封缸")
        );
        for s in [json!({"水":2,"色素":4,"封缸":0}), json!({"水":3,"封缸":0})] {
            assert!(ask(rule, s, &mask, 3).is_none());
        }
    }
}
