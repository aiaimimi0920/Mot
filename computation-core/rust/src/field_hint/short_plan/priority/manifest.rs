//! A manifest can identify a missing mandatory item without disclosing its
//! weight. Never quote a unit weight or claim that a particular load will fit.
use super::{number, Panel, Step};
use crate::field_hint::constraints::digit;

fn item(label: &str) -> bool {
    (1..=4).contains(&label.chars().count())
        && label.chars().all(|c| ('一'..='鿿').contains(&c))
        && !label.contains(['不', '勿', '禁', '无', '非'])
}

fn quota(part: &str) -> Option<(i64, &str)> {
    let (n, name) = digit(part)?;
    (n > 0 && item(name) && name.ends_with('箱')).then_some((n, name))
}

pub(super) fn cargo<'a>(p: &Panel<'_, 'a>) -> Option<Step<'a>> {
    let (cap, tail) = super::cargo_terms(p.text)?;
    let (first, second) = tail.strip_suffix("，发车后不能补装。")?.split_once('和')?;
    let (a, b) = (quota(first)?, quota(second)?);
    let weight = p.read("重量")?;
    if a.1 == b.1
        || cap == 0
        || weight > cap
        || p.read("发车")? != 0
        || p.trial["state"].as_object()?.len() != 4
    {
        return None;
    }
    let mut missing = 0;
    let mut loaded = 0;
    let mut next = None;
    let basis = ("重量", weight);
    for (count, label) in [a, b] {
        let held = p.read(label)?;
        if held > count {
            return None;
        }
        loaded += held;
        if held < count {
            // Both are required. Break ties in the order of the public
            // request, not the order of the buttons or a guessed weight.
            // Check every outstanding kind against the current mask, even
            // after choosing the first. Don't assume another will unlock.
            let permitted = p.pick(&format!("装{label}"), "public_required_load", basis)?;
            next.get_or_insert(permitted);
            missing += count - held;
        }
    }
    // Reserve a beat per box and one to depart; don't count on bulk loading.
    if (loaded == 0) != (weight == 0) {
        return None;
    }
    if missing == 0 {
        p.pick("发车", "public_load_complete", basis)
    } else if weight < cap && p.time > missing {
        next
    } else {
        None
    }
}

pub(super) fn exhibit<'a>(p: &Panel<'_, 'a>) -> Option<Step<'a>> {
    let (cap, tail) = super::exhibit_terms(p.text)?;
    let (required, tail) = tail.split_once("并保存至少")?;
    let (goal, tail) = number(tail, "", "种展品。")?;
    let (weight, kinds) = (p.read("重量")?, p.read("种类")?);
    if !tail.is_empty()
        || !item(required)
        || matches!(required, "重量" | "种类")
        || goal == 0
        || weight >= cap
        || p.read(required)? != 0
        || p.time < goal - kinds
    {
        return None;
    }
    // The displayed total must agree with the individual possession flags.
    let mut seen = 0;
    let mut available = 0;
    for name in p.trial["state"].as_object()?.keys() {
        if matches!(name.as_str(), "重量" | "种类") {
            continue;
        }
        if !item(name) {
            return None;
        }
        seen += p.read(name).filter(|n| *n <= 1)?;
        available += 1;
    }
    if seen != kinds || goal > available || (seen == 0) != (weight == 0) {
        return None;
    }
    p.pick(
        &format!("存{required}"),
        "public_required_exhibit",
        ("重量", weight),
    )
}
