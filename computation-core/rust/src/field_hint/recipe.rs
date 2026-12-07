//! A visible alternative yield is not a reason to prepare both branches again.
//! Handle the narrow, unambiguous two-way split; never infer what the other button does.
use super::constraints::digit;
use serde_json::Value;

fn demand(s: &str) -> Option<(i64, &str)> {
    let (n, tail) = digit(s)?;
    let label = tail.strip_prefix('个')?;
    (n > 0 && !label.is_empty()).then_some((n, label))
}

pub(super) fn pick<'a>(mask: &'a [String], t: &Value, rule: &str) -> Option<Option<&'a str>> {
    let (conversion, order) = rule.split_once('。')?;
    let (stock, outputs) = conversion.split_once('可')?;
    let verb = outputs.chars().next()?;
    if !matches!(verb, '切' | '裁' | '分') {
        return None;
    }
    let (pair, whole) = outputs[verb.len_utf8()..]
        .strip_prefix('两')?
        .split_once("或一")?;
    let (product, needs) = order.strip_suffix('。')?.split_once("需要")?;
    let read = |s: &str| t["state"][s].as_i64().filter(|v| *v >= 0);
    let decision = || -> Option<Option<&'a str>> {
        let names = [stock, pair, whole, product];
        for (i, label) in names.iter().enumerate() {
            if label.is_empty() || names[..i].contains(label) {
                return None;
            }
        }
        let (a, b) = needs.split_once('和')?;
        let (a, b) = (demand(a)?, demand(b)?);
        let (pairs, wholes) = match (a.1, b.1) {
            (p, w) if p == pair && w == whole => (a.0, b.0),
            (w, p) if p == pair && w == whole => (b.0, a.0),
            _ => return None,
        };
        if t["status"] != "playing" || read(product)? != 0 || read(stock)? == 0 {
            return None;
        }
        let (p, w) = (read(pair)?, read(whole)?);
        if p < pairs && w < wholes {
            // Both branches still needed: this redundancy rule does not rank them.
            return Some(None);
        }
        if w != wholes || pairs.checked_sub(p)? != 2 || t["remaining"].as_u64()? < 2 {
            return None;
        }
        let split = format!("对{verb}");
        let choice = mask.iter().find(|action| **action == split)?;
        Some(Some(choice.as_str()))
    };
    match decision() {
        Some(None) => None,     // not applicable
        x => Some(x.flatten()), // proved choice, or recognized but insufficient evidence
    }
}
