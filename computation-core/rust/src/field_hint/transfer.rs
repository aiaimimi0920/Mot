//! Small, explicit vocabulary for one-shot prerequisites. No fuzzy matching:
//! never extract a positive rule from a negation or an unrelated sentence.
use serde_json::Value;
type Hint<'a> = (&'a str, &'static str, Option<(&'static str, i64)>);

struct Stage {
    gauge: &'static [&'static str],
    prepare: &'static [&'static str],
    use_it: &'static [&'static str],
    origin: Option<&'static str>,
}
const TOKEN: Stage = Stage {
    gauge: &["铭牌", "通行牌"],
    prepare: &["取牌", "领取通行牌"],
    use_it: &["穿闸", "通过闸门"],
    origin: Some("房间"),
};
const TICKET: Stage = Stage {
    gauge: &["验票", "已检票"],
    prepare: &["验联票", "检票"],
    use_it: &["乘支线", "搭乘支线"],
    origin: Some("站"),
};
const BRAKE: Stage = Stage {
    gauge: &["压闸", "闸已压下"],
    prepare: &["压柄", "压下手柄"],
    use_it: &["拉盘", "提升"],
    origin: None,
};

fn unique<'a>(mask: &'a [String], words: &[&str]) -> Option<&'a str> {
    let mut it = mask.iter().filter(|s| words.contains(&s.as_str()));
    let found = it.next()?;
    it.next().is_none().then_some(found.as_str())
}
// A public prerequisite outranks button order. Validate the evidence in its
// own vocabulary first: a cleared warning and an acquired token have opposite polarity.
fn staged<'a>(
    mask: &'a [String],
    turns: u64,
    ready: bool,
    basis: (&'static str, i64),
    prepare: &[&str],
    release: &[&str],
) -> Option<Hint<'a>> {
    let (names, reason, minimum) = if ready {
        (release, "public_stage_ready", 1)
    } else {
        (prepare, "public_stage_missing", 2)
    };
    (turns >= minimum).then_some((unique(mask, names)?, reason, Some(basis)))
}
impl Stage {
    fn first<'a>(&self, mask: &'a [String], t: &Value) -> Option<Hint<'a>> {
        if self
            .origin
            .is_some_and(|k| t["state"][k].as_i64() != Some(0))
        {
            return None;
        }
        let mut meters = self.gauge.iter().filter(|k| t["state"].get(**k).is_some());
        let label = *meters.next()?;
        if meters.next().is_some() {
            return None;
        }
        let n = t["state"][label].as_i64()?;
        let ready = match n {
            0 => false,
            1 => true,
            _ => return None,
        };
        staged(
            mask,
            t["remaining"].as_u64()?,
            ready,
            (label, n),
            self.prepare,
            self.use_it,
        )
    }
}
pub(super) fn leak_rule(text: &str) -> Option<(i64, i64)> {
    let rule = text.strip_prefix("首拍刺孔后每拍流失")?;
    let (loss, tail) = super::constraints::digit(rule)?;
    let (target, tail) =
        super::constraints::digit(tail.strip_prefix("气；堵漏后可以重新充气，满")?)?;
    (tail == "气方可起浮。" && loss > 0 && target > 0).then_some((loss, target))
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
            let before_finish = t["remaining"].as_u64()?.checked_sub(1)?;
            staged(mask, before_finish, false, ("孔", 1), &["堵孔"], &["充气"])
        })());
    }
    if let Some(rule) = text.strip_prefix("质检把第") {
        return Some((|| {
            let (item, tail) = super::constraints::digit(rule)?;
            let state = &t["state"];
            if tail != "件标为返工件，普通装箱不会消除标记，错装无法追回。"
                || item == 0
                || state["生产"].as_i64()? != item
                || state["拒收"].as_i64()? != 0
                || state["装箱"].as_i64()? != 0
            {
                return None;
            }
            // Only advise on the named, still-unpacked batch. Do not assign
            // meanings to intermediate readings or infer what was packed.
            let mark = state["返工"].as_i64()?;
            if mark != 0 && mark != item {
                return None;
            }
            staged(
                mask,
                t["remaining"].as_u64()?,
                mark == 0,
                ("返工", mark),
                &["复检"],
                &["装箱"],
            )
        })());
    }
    // Normalize only declared equivalents, then compare the complete contract.
    // Keep this off the common path for unrelated games.
    if text.starts_with("起跳时") || text.starts_with("跳跃时") {
        let rule = text.replace("跳跃时", "起跳时").replace("积蓄力度", "蓄力");
        if rule == "起跳时蓄力决定落点，三至四为平台，落空结束。"
            && mask
                .iter()
                .any(|a| ["微调", "小幅调整"].contains(&a.as_str()))
            && !matches!(t["state"]["力"].as_i64(), Some(3 | 4))
        {
            // Both adjustments exist; neither their sign nor magnitude is given.
            return Some(None);
        }
        return None;
    }
    let stage = if text.starts_with("从入口") {
        let text = text
            .replace("携带", "带上")
            .replace("通行牌", "铭牌")
            .replace("单向闸门", "单向闸");
        if text != "从入口带上铭牌通过单向闸，交给闸外管理员。" {
            return None;
        }
        &TOKEN
    } else if text.starts_with("先乘支线") || text.starts_with("先搭乘支线") {
        let text = text
            .replace("搭乘", "乘")
            .replace("检票", "验票")
            .replace("出发后", "发车后");
        if text != "先乘支线再换干线。联票只有验票后才能换乘，发车后验票口关闭。"
        {
            return None;
        }
        &TICKET
    } else if text.starts_with("一人压") {
        let text = text.replace("压下闸柄", "压闸").replace("起吊", "提升");
        if text != "一人压闸，另一人提升；闸只维持一次提升，连拉会滑到底。"
        {
            return None;
        }
        &BRAKE
    } else {
        return None;
    };
    Some(stage.first(mask, t))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn answer(rule: &str, state: Value, mask: &[&str], turns: u64) -> Option<String> {
        select(
            &mask.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            &json!({"state":state,"remaining":turns}),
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
        }
    }
}
