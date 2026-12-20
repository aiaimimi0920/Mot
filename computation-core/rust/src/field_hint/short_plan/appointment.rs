//! One exposed rendezvous, not a repeating schedule. Offset zero means the
//! next player action must use the window. Every preparatory action costs a turn.
use super::{budget, meter, number, Basis, Step};
use serde_json::Value;

struct Window {
    offset: i64,
    // Remaining prerequisites, in causal order (e.g. set before curtain).
    prepare: &'static [&'static str],
    wait: Option<&'static str>,
    finish: &'static str,
    basis: Basis,
}
impl Window {
    fn first(&self, time: i64, legal: &[String]) -> Option<Step> {
        if self.offset < self.prepare.len() as i64 || self.offset >= time {
            return None;
        }
        // Without a known harmless wait, do not assume redoing a completed
        // prerequisite is a no-op to fill spare turns.
        if self.offset > self.prepare.len() as i64 && self.wait.is_none() {
            return None;
        }
        let name = if self.offset == 0 {
            self.finish
        } else if let Some(first) = self.prepare.first() {
            first
        } else {
            self.wait?
        };
        legal
            .iter()
            .any(|s| s == name)
            .then_some((name, self.basis))
    }
}
fn bit(t: &Value, name: &str) -> Option<bool> {
    match meter(t, name)? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}
fn offset(t: &Value, beat: i64) -> Option<i64> {
    // The panel counts completed turns; the pending action is turn+1.
    Some(beat - meter_turn(t)? - 1)
}
fn meter_turn(t: &Value) -> Option<i64> {
    t["turn"].as_i64().filter(|n| (0..=999).contains(n))
}
pub(super) fn plan(t: &Value, text: &str, legal: &[String]) -> Option<Option<Step>> {
    let build: fn(&Value, &str) -> Option<Window> = if text.starts_with("闸门第") {
        gate
    } else if text.starts_with("灯光必须准时") {
        stage
    } else if text.starts_with("冰排每回合") {
        raft
    } else {
        return None;
    };
    Some(build(t, text).and_then(|w| w.first(budget(t)?, legal)))
}
fn gate(t: &Value, text: &str) -> Option<Window> {
    let (beat, rest) = number(text, "闸门第", "拍开始时打开，提前冲会撞闸。")?;
    let offset = offset(t, beat)?;
    let open = bit(t, "门窗")?;
    if !rest.is_empty() || open != (offset == 0) || bit(t, "通过")? || bit(t, "碰撞")? {
        return None;
    }
    Some(Window {
        offset,
        prepare: &[],
        wait: Some("候门"),
        finish: "穿门",
        basis: ("门窗", open as i64),
    })
}
fn stage(t: &Value, text: &str) -> Option<Window> {
    let (beat, rest) = number(
        text,
        "灯光必须准时在第",
        "拍点亮，同时布景和幕布都须就位，抢先开灯会暴露后台。",
    )?;
    if !rest.is_empty() || bit(t, "灯")? || bit(t, "穿帮")? {
        return None;
    }
    let scenery = bit(t, "景")?;
    let curtain = bit(t, "幕")?;
    let prepare: &[&str] = match (scenery, curtain) {
        (false, false) => &["布景", "拉幕"],
        (false, true) => &["布景"],
        (true, false) => &["拉幕"],
        (true, true) => &[],
    };
    Some(Window {
        offset: offset(t, beat)?,
        prepare,
        wait: None,
        finish: "点亮",
        basis: ("幕", curtain as i64),
    })
}
fn raft(t: &Value, text: &str) -> Option<Window> {
    let (rate, tail) = number(text, "冰排每回合东漂", "格，渡口在第")?;
    let (port, rest) = number(tail, "", "格，载人后才能靠岸。")?;
    let pos = meter(t, "漂位")?;
    let distance = port - pos;
    if !rest.is_empty() || rate == 0 || distance < 0 || distance % rate != 0 || bit(t, "到岸")? {
        return None;
    }
    let aboard = bit(t, "在排")?;
    Some(Window {
        offset: distance / rate,
        prepare: if aboard { &[] } else { &["登排"] },
        wait: Some("观流"),
        finish: "靠岸",
        basis: ("漂位", pos),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn choose(t: &Value, mask: &[&str]) -> Option<&'static str> {
        plan(
            t,
            t["objective"].as_str().unwrap(),
            &mask.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        )
        .unwrap()
        .map(|s| s.0)
    }
    #[test]
    fn compare_clock_and_public_window_before_acting() {
        let mut t = json!({"id":"unrelated","title":"其他情形","turn":2,"remaining":2,
            "objective":"闸门第四拍开始时打开，提前冲会撞闸。","state":{"门窗":0,"碰撞":0,"通过":0}});
        let mask = ["穿门", "候门"];
        assert_eq!(choose(&t, &mask), Some("候门"));
        t["remaining"] = json!(1);
        assert_eq!(choose(&t, &mask), None);
        t["turn"] = json!(3);
        assert_eq!(choose(&t, &mask), None); // closed despite scheduled opening
        t["state"]["门窗"] = json!(1);
        assert_eq!(choose(&t, &mask), Some("穿门"));
        assert_eq!(choose(&t, &["候门"]), None);
    }
    #[test]
    fn preparation_must_fit_before_arrival_not_on_arrival() {
        let mut t = json!({"id":"renamed","title":"无关","remaining":2,
            "objective":"冰排每回合东漂两格，渡口在第四格，载人后才能靠岸。","state":{"漂位":2,"在排":0,"到岸":0}});
        let mask = ["靠岸", "登排", "观流"];
        assert_eq!(choose(&t, &mask), Some("登排"));
        t["state"]["在排"] = json!(1);
        assert_eq!(choose(&t, &mask), Some("观流"));
        t["state"]["漂位"] = json!(3);
        assert_eq!(choose(&t, &mask), None); // skips the dock
        t["state"]["漂位"] = json!(4);
        assert_eq!(choose(&t, &mask), Some("靠岸"));
        t["state"]["在排"] = json!(0);
        assert_eq!(choose(&t, &mask), None);
    }
    #[test]
    fn stage_never_substitutes_early_light_for_missing_preparation() {
        let mut t = json!({"remaining":3,"turn":2,"objective":"灯光必须准时在第四拍点亮，同时布景和幕布都须就位，抢先开灯会暴露后台。","state":{"景":0,"幕":0,"灯":0,"穿帮":0}});
        let mask = ["点亮", "拉幕", "布景"];
        assert_eq!(choose(&t, &mask), None);
        t["state"]["景"] = json!(1);
        assert_eq!(choose(&t, &mask), Some("拉幕"));
        t["state"]["幕"] = json!(1);
        assert_eq!(choose(&t, &mask), None); // no documented wait
        t["turn"] = json!(3);
        assert_eq!(choose(&t, &mask), Some("点亮"));
    }
}
