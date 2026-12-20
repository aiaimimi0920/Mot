//! Small, explicit vocabulary for one-shot prerequisites. No fuzzy matching:
//! never extract a positive rule from a negation or an unrelated sentence.
use serde_json::Value;
pub(super) mod journey;
pub(super) mod stages;
type Hint<'a> = (&'a str, &'static str, Option<(&'static str, i64)>);

pub(super) fn leak_rule(text: &str) -> Option<(i64, i64)> {
    let rule = text.strip_prefix("首拍刺孔后每拍流失")?;
    let (loss, tail) = super::constraints::digit(rule)?;
    let (target, tail) =
        super::constraints::digit(tail.strip_prefix("气；堵漏后可以重新充气，满")?)?;
    (tail == "气方可起浮。" && loss > 0 && target > 0).then_some((loss, target))
}
fn platform_clause(text: &str) -> Option<&str> {
    let tail = text
        .strip_prefix("起跳时")
        .or_else(|| text.strip_prefix("跳跃时"))?;
    let tail = tail
        .strip_prefix("蓄力")
        .or_else(|| tail.strip_prefix("积蓄力度"))?;
    tail.strip_prefix("决定落点，")
}
pub(super) fn platform(text: &str) -> Option<(i64, i64)> {
    let (low, tail) = super::digit(platform_clause(text)?)?;
    let (high, tail) = super::digit(tail.strip_prefix('至')?)?;
    (tail == "为平台，落空结束。" && low <= high).then_some((low, high))
}

pub(super) fn grounded_force(t: &Value) -> Option<i64> {
    let state = t["state"].as_object()?;
    if !state.iter().all(|(k, v)| match k.as_str() {
        "力" => true,
        "腾空" | "落点" | "落空" => v == 0,
        _ => false,
    }) {
        return None;
    }
    state.get("力")?.as_i64().filter(|n| (0..=999).contains(n))
}

pub(super) fn unknown_adjustment(mask: &[String], t: &Value, text: &str) -> bool {
    platform(text).is_some_and(|(lo, hi)| {
        mask.iter()
            .any(|a| matches!(a.as_str(), "蓄力" | "微调" | "小幅调整"))
            && grounded_force(t).is_none_or(|n| !(lo..=hi).contains(&n))
    })
}
pub(super) fn select<'a>(mask: &'a [String], t: &Value, text: &str) -> Option<Option<Hint<'a>>> {
    if text.starts_with("首拍刺孔") {
        return Some((|| {
            let (_, target) = leak_rule(text)?;
            let s = &t["state"];
            if t["status"] != "playing"
                || t["turn"].as_u64()? == 0
                || s["起浮"] != 0
                || s["孔"] != 1
                || s["气"].as_u64()? >= target as u64
            {
                return None;
            }
            // Reserve the final operation in addition to preparation and use.
            // This is a necessary order, not a prediction of refill yield.
            stages::Step::new(&["堵孔"], "public_stage_missing", ("孔", 1), 3)
                .choose(mask, t["remaining"].as_u64()?)
                .ok()
        })());
    }
    if platform_clause(text).is_some() {
        // An invalid range must not fall through to the first menu entry.
        return Some((|| {
            let (lo, hi) = platform(text)?;
            let n = grounded_force(t)?;
            let left = t["remaining"].as_u64()?;
            if t["status"] != "playing" || left == 0 {
                return None;
            }
            let (name, reason) = if (lo..=hi).contains(&n) {
                ("起跳", "public_finish")
            } else if t["turn"] == 0
                && n == 0
                && lo > 0
                && left > 1
                && mask.iter().any(|a| a == "起跳")
                && mask.iter().all(|a| matches!(a.as_str(), "起跳" | "蓄力"))
            {
                // Charge is the sole preparation before any action. Its
                // unknown dose never justifies repeatedly offering it.
                ("蓄力", "public_stage_missing")
            } else {
                return None;
            };
            let action = mask.iter().find(|a| a.as_str() == name)?;
            Some((action.as_str(), reason, Some(("力", n))))
        })());
    }
    stages::plan(mask, t, text).map(Result::ok)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn answer(rule: &str, state: Value, mask: &[&str], turns: u64) -> Option<String> {
        select(
            &mask.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            &json!({"state":state,"remaining":turns,"status":"playing","turn":1}),
            rule,
        )
        .unwrap()
        .map(|s| s.0.to_owned())
    }
    #[test]
    fn understood_fact_survives_wording_and_button_rename() {
        let text = "一人压下闸柄，另一人起吊；闸只维持一次起吊，连拉会滑到底。";
        let mask = ["提升", "压下手柄"];
        assert_eq!(
            answer(text, json!({"闸已压下":0}), &mask, 2).as_deref(),
            Some("压下手柄")
        );
        assert_eq!(
            answer(text, json!({"闸已压下":1}), &mask, 1).as_deref(),
            Some("提升")
        );
        assert!(answer(text, json!({"闸已压下":1,"压闸":0}), &mask, 2).is_none());
    }
    #[test]
    fn irreversible_departure_reserves_preparation_even_with_aliases() {
        for (rule, state, mask, first) in [
            (
                "从入口携带通行牌通过单向闸门，交给闸外管理员。",
                json!({"房间":0,"通行牌":0}),
                ["通过闸门", "领取通行牌"],
                "领取通行牌",
            ),
            (
                "先搭乘支线再换干线。联票只有检票后才能换乘，出发后检票口关闭。",
                json!({"站":0,"已检票":0}),
                ["搭乘支线", "检票"],
                "检票",
            ),
        ] {
            assert_eq!(
                answer(rule, state.clone(), &mask, 2).as_deref(),
                Some(first)
            );
            assert!(answer(rule, state.clone(), &mask, 1).is_none());
            assert!(answer(rule, state, &mask[..1], 2).is_none());
        }
    }
    #[test]
    fn synonyms_do_not_reveal_unknown_adjustment_effects() {
        for (rule, adjust) in [
            ("起跳时蓄力决定落点，三至四为平台，落空结束。", "微调"),
            (
                "跳跃时积蓄力度决定落点，三至四为平台，落空结束。",
                "小幅调整",
            ),
        ] {
            assert!(answer(rule, json!({"力":2}), &["蓄力", adjust, "起跳"], 3).is_none());
            assert_eq!(
                answer(rule, json!({"力":3}), &["蓄力", adjust, "起跳"], 3).as_deref(),
                Some("起跳")
            );
        }
    }
}
