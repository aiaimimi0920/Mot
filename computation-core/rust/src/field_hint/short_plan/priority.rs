//! Rank the next operation against a public limit. A missing input to a
//! recognized comparison must not turn into a first-button suggestion.
use super::{meter, number, Basis};
use serde_json::Value;
mod manifest;
#[cfg(test)]
mod tests;

type Step<'a> = (&'a str, &'static str, Basis);

struct Panel<'t, 'a> {
    trial: &'t Value,
    text: &'t str,
    legal: &'a [String],
    time: i64,
}

pub(in crate::field_hint) fn select<'a>(
    legal: &'a [String],
    trial: &Value,
    text: &str,
) -> Option<Option<Step<'a>>> {
    let rule = if text.contains("炉火每拍") {
        kiln
    } else if text.contains("维持舱温") {
        cabin
    } else if text.contains("潮土内幼苗") {
        soil
    } else if text.contains("繁殖季末") {
        reserve
    } else if text.contains("牵引先移动") {
        position
    } else if text.contains("洪峰使水位") {
        peak
    } else if text.contains("货车最多承重") {
        manifest::cargo
    } else if text.contains("展柜可带") {
        manifest::exhibit
    } else {
        return None;
    };
    Some((|| {
        if trial["status"] != "playing" {
            return None;
        }
        let time = trial["remaining"]
            .as_i64()
            .filter(|n| (1..=100).contains(n))?;
        rule(&Panel {
            trial,
            text,
            legal,
            time,
        })
    })())
}

impl<'a> Panel<'_, 'a> {
    fn read(&self, label: &str) -> Option<i64> {
        meter(self.trial, label)
    }

    // Reserve a beat for each unfinished job, and at least one preparation
    // beat if the current stock won't cover them. No assumed refill yield.
    fn fits(&self, jobs: i64, needs_prep: bool) -> bool {
        jobs > 0 && jobs + i64::from(needs_prep) <= self.time
    }

    fn pick(&self, name: &str, reason: &'static str, basis: Basis) -> Option<Step<'a>> {
        let choice = self.legal.iter().find(|a| a.as_str() == name)?;
        Some((choice.as_str(), reason, basis))
    }
}

fn kiln<'a>(p: &Panel<'_, 'a>) -> Option<Step<'a>> {
    let (loss, tail) = number(p.text, "炉火每拍下降", "格，温度至少")?;
    let (min, tail) = number(tail, "", "才能烧出一壶。用")?;
    let (budget, tail) = number(tail, "", "块煤烧")?;
    let (goal, tail) = number(tail, "", "壶。")?;
    let (heat, coal, left) = (p.read("火")?, p.read("煤")?, goal - p.read("壶")?);
    if !tail.is_empty() || loss == 0 || min == 0 || budget == 0 || coal > budget {
        return None;
    }
    // The operation sees the pre-decay reading; the last pot need not
    // preserve a working temperature for another beat.
    let needs_coal = heat - (left - 1) * loss < min;
    if !p.fits(left, needs_coal) || (needs_coal && coal == 0) {
        return None;
    }
    let (action, reason) = if heat >= min {
        ("烧壶", "public_heat_ready")
    } else {
        ("添煤", "public_heat_low")
    };
    p.pick(action, reason, ("火", heat))
}

fn cabin_heat(t: &Value, text: &str) -> Option<(i64, i64, i64, i64)> {
    let (floor, tail) = number(text, "维持舱温高于", "的同时完成")?;
    let (goal, tail) = number(tail, "", "块电路板焊接，每回合散")?;
    let (loss, tail) = number(tail, "", "格热。")?;
    let (heat, left) = (meter(t, "热")?, goal - meter(t, "板")?);
    // The strict floor applies after the final beat as well.
    (tail.is_empty() && loss > 0 && heat > floor && left > 0).then_some((
        heat,
        left,
        floor,
        heat - left * loss,
    ))
}

fn cabin<'a>(p: &Panel<'_, 'a>) -> Option<Step<'a>> {
    let (heat, left, floor, projected) = cabin_heat(p.trial, p.text)?;
    let needs_heat = projected <= floor;
    if !p.fits(left, needs_heat) {
        return None;
    }
    let (action, reason) = if needs_heat {
        ("添燃料", "public_heat_reserve")
    } else {
        ("焊接", "public_heat_margin")
    };
    p.pick(action, reason, ("热", heat))
}

pub(in crate::field_hint) fn cabin_hold(legal: &[String], t: &Value, text: &str) -> Option<String> {
    if !matches!(legal, [choice] if choice == "焊接") {
        return None;
    }
    let (_, left, floor, projected) = cabin_heat(t, text)?;
    let time = t["remaining"].as_i64().filter(|n| (1..=100).contains(n))?;
    if left > time || projected > floor {
        return None;
    }
    Some(format!(
        "如果不补热，光算接下来 {left} 拍的散热，热量会降到 {projected}，要求高于 {floor}。当前没有添燃料选项，先别连续焊接。"
    ))
}

fn soil_terms(text: &str) -> Option<(i64, i64)> {
    let (cost, tail) = number(text, "潮土内幼苗每回合生长并消耗", "水。水位超过")?;
    let (cap, tail) = number(tail, "", "则烂根。")?;
    (tail.is_empty() && cost > 0 && cost <= cap).then_some((cost, cap))
}

fn cargo_terms(text: &str) -> Option<(i64, &str)> {
    number(text, "货车最多承重", "；码头需要")
}

fn exhibit_terms(text: &str) -> Option<(i64, &str)> {
    number(text, "展柜可带", "重量。保护")
}

// An optional preview cannot substitute a different bound for the one
// already used to make the proposal.
pub(crate) fn declared_cap(t: &Value) -> Option<(&'static str, i64)> {
    let text = t["objective"].as_str()?;
    if let Some((cap, _)) = cargo_terms(text).or_else(|| exhibit_terms(text)) {
        return Some(("重量", cap));
    }
    soil_terms(text).map(|(_, cap)| ("水", cap))
}

fn soil<'a>(p: &Panel<'_, 'a>) -> Option<Step<'a>> {
    let (cost, cap) = soil_terms(p.text)?;
    let water = p.read("水")?;
    if water > cap || p.read("烂根")? != 0 {
        return None;
    }
    // Sufficient now is enough reason not to add more. Don't infer either
    // the dose or when the upper bound is checked from a previous net change.
    let (action, reason) = if water >= cost {
        ("养护", "public_soil_moist")
    } else if water == 0 {
        ("灌溉", "public_soil_dry")
    } else {
        return None;
    };
    p.pick(action, reason, ("水", water))
}

fn reserve<'a>(p: &Panel<'_, 'a>) -> Option<Step<'a>> {
    let (yield_per_fish, tail) = number(p.text, "每条亲鱼在繁殖季末产", "尾幼鱼；捕足")?;
    let (goal, tail) = number(tail, "", "尾，至少留")?;
    let (floor, tail) = number(tail, "", "尾鱼种。")?;
    let (stock, left) = (p.read("鱼")?, goal - p.read("捕获")?);
    if !tail.is_empty() || yield_per_fish == 0 || floor == 0 || stock == 0 || left <= 0 {
        return None;
    }
    let (action, reason) = if stock <= floor && p.time >= 2 {
        ("放养", "public_keep_stock")
    } else if stock - floor >= left {
        ("捕捞", "public_stock_surplus")
    } else {
        // A partial surplus would require knowing batch size or season timing.
        return None;
    };
    p.pick(action, reason, ("鱼", stock))
}

fn position<'a>(p: &Panel<'_, 'a>) -> Option<Step<'a>> {
    let (goal, tail) = number(
        p.text,
        "在石像移过终点前把它定在第",
        "格；牵引先移动，冻结只维持本回合。",
    )?;
    let pos = p.read("格")?;
    if !tail.is_empty() || goal == 0 || p.read("已标")? != 0 || p.read("冰")? != 0 {
        return None;
    }
    let (action, reason) = if pos == goal {
        ("标定", "public_at_marker")
    } else if pos < goal && p.time >= 2 {
        ("牵引", "public_move_first")
    } else {
        return None;
    };
    p.pick(action, reason, ("格", pos))
}

fn peak<'a>(p: &Panel<'_, 'a>) -> Option<Step<'a>> {
    let (event, tail) = number(p.text, "第", "拍洪峰使水位增加")?;
    let (rise, tail) = number(tail, "", "，围堤高度不足会溢流，熬过峰值再开泄洪口。")?;
    let height = p.read("堤")?;
    if !tail.is_empty()
        || rise == 0
        || p.trial["turn"].as_u64()?.checked_add(1)? != event as u64
        || p.time < 2
        || p.read("排洪")? != 0
        || p.read("漫堤")? != 0
        || height >= p.read("水位")? + rise
    {
        return None;
    }
    p.pick("垒堤", "public_peak_gap", ("堤", height))
}
