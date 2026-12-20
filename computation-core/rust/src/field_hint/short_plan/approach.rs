//! Rank a single legal step before a disclosed waypoint. A manual preparation
//! takes its own turn; an automatic process advances even while preparing.
use super::{budget, meter, number, Basis};
use serde_json::Value;

struct Approach {
    gap: i64,
    ready: bool,
    automatic: bool,
    basis: Basis,
    advance: &'static str,
    prepare: &'static str,
}

fn read(t: &Value, text: &str, automatic: bool) -> Option<Approach> {
    let (gap, ready, basis, advance, prepare) = if automatic {
        let (point, rest) = number(
            text,
            "无人机每拍自动前进一步并耗电；巡航车需要在会合点（",
            "格）前充好电池。",
        )?;
        let pos = meter(t, "机位")?;
        if !rest.is_empty() || meter(t, "机电")? == 0 {
            return None;
        }
        // Spare charge is a stock reading, not the lantern's binary flag.
        let ready = meter(t, "备电")? > 0;
        (point - pos, ready, ("机位", pos), "等待", "备电")
    } else {
        let (cost, rest) = number(text, "旅客每行一段耗", "格灯油；第")?;
        let (point, rest) = number(rest, "", "段有风，未加罩会熄灯。")?;
        let pos = meter(t, "行程")?;
        if !rest.is_empty()
            || cost == 0
            || meter(t, "熄灯")? != 0
            || meter(t, "油")? < cost * (point - pos)
        {
            return None;
        }
        let ready = match meter(t, "罩")? {
            0 => false,
            1 => true,
            _ => return None,
        };
        (point - pos, ready, ("行程", pos), "行进", "加罩")
    };
    let time = budget(t)?;
    let can_prepare_or_advance = gap > 0 && gap + i64::from(!automatic && !ready) <= time;
    let can_swap_now = automatic && gap == 0 && ready;
    (can_prepare_or_advance || can_swap_now).then_some(Approach {
        gap,
        ready,
        automatic,
        basis,
        advance,
        prepare,
    })
}

pub(in crate::field_hint) fn select<'a>(
    legal: &'a [String],
    t: &Value,
    text: &str,
) -> Option<Option<(&'a str, Basis)>> {
    let automatic = if text.starts_with("无人机每拍") {
        true
    } else if text.starts_with("旅客每行") {
        false
    } else {
        return None;
    };
    Some(read(t, text, automatic).and_then(|a| {
        // At the last opportunity prefer preparation, never the dangerous
        // advance. Earlier, either step is acceptable if its button exists.
        let allowed = |s: &str| legal.iter().find(|x| x.as_str() == s);
        // At the disclosed meeting point, use the visible swap only while
        // the spare is ready and the button is currently offered. Do not
        // infer a battery yield or replace a missing swap by waiting.
        if a.automatic && a.gap == 0 {
            return Some((allowed("换电")?.as_str(), a.basis));
        }
        let advance = (a.ready || a.gap > 1).then(|| allowed(a.advance)).flatten();
        let prepare = (!a.ready).then(|| allowed(a.prepare)).flatten();
        // With an automatic clock, preparing early also makes forward progress.
        let choice = if a.automatic {
            prepare.or(advance)
        } else {
            advance.or(prepare)
        }?;
        Some((choice.as_str(), a.basis))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn pick(t: &Value, text: &str, mask: &[&str]) -> Option<String> {
        select(
            &mask.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            t,
            text,
        )
        .unwrap()
        .map(|s| s.0.to_owned())
    }
    #[test]
    fn wind_position_and_oil_cost_change_the_manual_choice() {
        let mut t = json!({"remaining":3,"state":{"罩":0,"行程":1,"油":4,"熄灯":0}});
        let mask = ["加罩", "行进"];
        let text = "旅客每行一段耗两格灯油；第三段有风，未加罩会熄灯。";
        assert_eq!(pick(&t, text, &mask).as_deref(), Some("行进"));
        let near = text.replace("第三", "第二");
        assert_eq!(pick(&t, &near, &mask).as_deref(), Some("加罩"));
        assert_eq!(pick(&t, &near, &["行进"]), None);
        t["remaining"] = json!(1);
        assert_eq!(pick(&t, &near, &mask), None);
        t["state"]["罩"] = json!(1);
        assert_eq!(pick(&t, &near, &mask).as_deref(), Some("行进"));
        t["state"]["油"] = json!(1);
        assert_eq!(pick(&t, &near, &mask), None);
    }
    #[test]
    fn automatic_preparation_uses_the_last_tick_only_if_unfinished() {
        let mut t = json!({"remaining":1,"state":{"机位":2,"机电":1,"备电":0}});
        let text = "无人机每拍自动前进一步并耗电；巡航车需要在会合点（三格）前充好电池。";
        let mask = ["等待", "备电"];
        assert_eq!(pick(&t, text, &mask).as_deref(), Some("备电"));
        assert_eq!(pick(&t, text, &["等待"]), None);
        assert_eq!(pick(&t, &text.replace("三格", "二格"), &mask), None);
        t["state"]["备电"] = json!(1);
        assert_eq!(pick(&t, text, &mask).as_deref(), Some("等待"));
        assert_eq!(pick(&t, text, &["备电"]), None);
        t["state"]["机电"] = Value::Null;
        assert_eq!(pick(&t, text, &mask), None);
    }
}
