//! Public meter mechanisms. Explore only effects decoded from the brief
//! and current button labels. Return one edge, not a route or a guaranteed win.
use super::{budget, meter, number, search, Step};
use crate::field_hint::constraints::digit;
use serde_json::Value;
mod additive;
#[cfg(test)]
mod additive_tests;
mod declared;
mod feedback;
#[cfg(test)]
mod feedback_tests;
mod model;
mod projection;
#[cfg(test)]
mod risk_tests;
#[cfg(test)]
mod trigger_tests;
#[cfg(test)]
mod windows_tests;
pub(crate) use declared::recognizes;
use model::{Effect, Model};
pub(crate) use projection::{PanelProjection, Residual};

type State = (i64, i64);
pub(super) fn plan(t: &Value, text: &str, legal: &[String]) -> Option<Option<Step>> {
    if !text.starts_with("双联开关") && !text.starts_with("左右仓库存") {
        return None;
    }
    Some((|| {
        let model = legacy(t, text)?;
        let basis = ("左", model.start[0]);
        let path = model.route(legal, &[], budget(t)?)?;
        Some((path.first, basis))
    })())
}

// A measure of the *current* target, not a forecast of the remaining moves.
// One transfer may close several boxes of the gap; a switch can flip two flags.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Goal {
    Balance,
    Lights,
    Readings,
    Resources,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Gap {
    pub amount: i64,
    pub goal: Goal,
    pub modeled_button: bool,
}

fn legacy(t: &Value, text: &str) -> Option<Model<'static>> {
    let start = (meter(t, "左")?, meter(t, "右")?);
    if text.starts_with("双联开关") {
        switches(text, start)
    } else {
        stores(text, start)
    }
}

fn read(t: &Value) -> Option<Model<'_>> {
    let text = t["objective"].as_str()?;
    if recognizes(text) {
        declared::parse(t, text)
    } else {
        legacy(t, text)
    }
}

pub(crate) fn observation(
    t: &Value,
    button: Option<&str>,
    legal: &[String],
) -> Option<(Gap, Option<PanelProjection>)> {
    let model = read(t)?;
    let gap = Gap {
        amount: model.gap(),
        goal: model.goal,
        // A declared wait or an event that exactly offsets an action can
        // advance the clock without moving a meter.
        modeled_button: button.is_some_and(|name| model.counts_for_stall(name)),
    };
    Some((gap, PanelProjection::read(&model, legal)))
}

// Excluded labels are removed for the entire hypothetical route. Merely
// changing the first button and then depending on a stalled move is not a fix.
pub(crate) fn route<'a>(
    t: &'a Value,
    legal: &[String],
    excluded: &[&str],
) -> Option<search::Route<'a>> {
    read(t)?.route(legal, excluded, budget(t)?)
}

// A probe is not a detour. The ordinary route must have one spare turn,
// and after a successful press we must be able to finish without this key.
// Only exact, static two-meter declarations admit this check.
pub(crate) fn retry_tail(t: &Value, legal: &[String], button: &str) -> Option<i64> {
    let mut model = read(t)?;
    let left = budget(t)? - 1;
    if model.goal != Goal::Readings || model.route(legal, &[], left)?.first != button {
        return None;
    }
    let action = model.actions.iter().find(|a| a.name == button)?;
    let gap = model.gap();
    model.start = model.settle(action, model.start)?.0;
    match model.gap() {
        0 => Some(0),
        next if next < gap => Some(model.route(legal, &[button], left)?.turns),
        _ => None,
    }
}

pub(crate) struct Risk<'a> {
    pub button: &'a str,
    pub residual: Residual,
    pub excluded: Vec<&'a str>,
    pub newly_detected: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PlanKind {
    Declared,
    Detour,
    Recheck,
}

pub(crate) struct Plan<'a> {
    pub first: &'a str,
    pub explanation: String,
    pub kind: PlanKind,
}

pub(crate) fn declared_route<'a>(
    t: &'a Value,
    legal: &[String],
    risk: Option<Risk>,
) -> Result<Plan<'a>, &'static str> {
    let text = t["objective"].as_str().ok_or("没有可核实的题面。")?;
    let model = declared::parse(t, text).ok_or(if text.contains("多表目标") {
        "多表读数、目标、按键规则、事件或拍末限制不完整或有冲突，先不建议操作。"
    } else {
        "双表目标、读数或按键效果不完整，先不建议操作。"
    })?;
    if model.gap() == 0 {
        return Err("当前读数已符合目标，等游戏确认结果。");
    }
    let time = budget(t).ok_or("没有可核实的剩余回合。")?;
    let route = model
        .route(legal, &[], time)
        .ok_or("按当前可用操作和剩余回合，未找到能核实的完整路线。")?;
    // A deviation can only restrict a verified public plan, never make an
    // otherwise impossible puzzle solvable or grant a missing button.
    let (checked, kind) = match risk {
        Some(r) => feedback::choose(&model, legal, time, route, &r)
            .ok_or("若近期偏差延续，在剩余回合内未找到两种情况下都能核实的走法，先不建议操作。")?,
        None => (route, PlanKind::Declared),
    };
    let search::Route { turns, first } = checked;
    if model.conditional() {
        use std::fmt::Write;
        let forecast = model
            .forecast(first)
            .ok_or("无法核实本拍结算，先不建议操作。")?;
        let mut explanation = String::with_capacity(64 + forecast.len());
        match kind {
            PlanKind::Declared => {
                let _ = write!(
                    explanation,
                    "按题面有一条 {turns} 拍的走法。先试「{first}」。"
                );
            }
            PlanKind::Detour => {
                let _ = write!(
                    explanation,
                    "有一条最多 {turns} 拍的走法。先试「{first}」。"
                );
            }
            PlanKind::Recheck => {
                let _ = write!(
                    explanation,
                    "按题面有一条 {turns} 拍的走法。先试「{first}」，看结算再定下一步。"
                );
            }
        }
        explanation.push_str(&forecast);
        return Ok(Plan {
            first,
            explanation,
            kind,
        });
    }
    let basis = match model.goal {
        Goal::Resources if !model.windows.is_empty() => "多表目标、按键效果和逐拍限制",
        Goal::Resources => "多表目标和按键效果",
        _ => "双表目标和按键效果",
    };
    Ok(Plan {
        first,
        explanation: format!("按{basis}，有一条 {turns} 拍的走法。先试「{first}」，再看实际结算。"),
        kind: PlanKind::Declared,
    })
}
fn side(text: &str) -> Option<(State, &str)> {
    if let Some(t) = text.strip_prefix('左') {
        Some(((1, 0), t))
    } else {
        Some(((0, 1), text.strip_prefix('右')?))
    }
}
fn switches(text: &str, (l, r): State) -> Option<Model<'static>> {
    let (single, tail) = side(text.strip_prefix("双联开关翻两板，单联只翻")?)?;
    let (target, tail) = side(tail.strip_prefix("板；两板须一明一暗，")?)?;
    if tail != "板亮。" || l > 1 || r > 1 {
        return None;
    }
    let actions = [
        ("双联", Effect::Flip(1, 1)),
        ("单联", Effect::Flip(single.0, single.1)),
    ];
    Some(Model::pair((l, r), target, Goal::Lights, actions))
}
fn stores(text: &str, (l, r): State) -> Option<Model<'static>> {
    let (initial_l, tail) = number(text, "左右仓库存为", "和")?;
    let (initial_r, tail) = number(tail, "", "。小车每次从左仓最多运")?;
    let (limit, tail) = number(tail, "", "箱，实现两仓均衡。")?;
    let total = l + r;
    if !tail.is_empty() || limit == 0 || total != initial_l + initial_r || total % 2 != 0 {
        return None;
    }
    // Only supported labels are returned to the caller. The amount is read
    // from the label, not inferred from its position in the legal mask.
    let mut edges = [("", Effect::Add([0; 4])); 6];
    let mut edge_len = 0usize;
    for name in ["运一", "运二", "运三", "退一", "退二", "退三"] {
        let (forward, amount) = if let Some(t) = name.strip_prefix('运') {
            (true, t)
        } else {
            (false, name.strip_prefix('退')?)
        };
        let (n, rest) = digit(amount)?;
        if rest.is_empty() && n <= limit {
            let amount = if forward { n } else { -n };
            edges[edge_len] = (name, Effect::Add([-amount, amount, 0, 0]));
            edge_len += 1;
        }
    }
    Some(Model::pair(
        (l, r),
        (total / 2, total / 2),
        Goal::Balance,
        edges[..edge_len].iter().copied(),
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn hint(t: &Value, mask: &[&str]) -> Option<&'static str> {
        plan(
            t,
            t["objective"].as_str().unwrap(),
            &mask.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        )
        .unwrap()
        .map(|s| s.0)
    }
    #[test]
    fn declared_side_and_goal_change_the_move() {
        let mut t = json!({"id":"other","remaining":1,"state":{"左":1,"右":1},"objective":"双联开关翻两板，单联只翻右板；两板须一明一暗，左板亮。"});
        let mask = ["双联", "单联"];
        assert_eq!(hint(&t, &mask), Some("单联"));
        t["objective"] = json!("双联开关翻两板，单联只翻右板；两板须一明一暗，右板亮。");
        assert_eq!(hint(&t, &mask), None); // the same visible switch now cannot finish in one turn
        t["remaining"] = json!(2);
        assert!(hint(&t, &mask).is_some());
        t["objective"] = json!("双联开关翻两板，单联只翻左板；两板须一明一暗，右板亮。");
        assert_eq!(hint(&t, &mask), Some("单联"));
        assert!(hint(&t, &["双联"]).is_none());
    }
    #[test]
    fn stock_conservation_direction_and_authorized_quantities() {
        let mut t = json!({"objective":"左右仓库存为六和零。小车每次从左仓最多运两箱，实现两仓均衡。","state":{"左":4,"右":2},"remaining":1});
        let mask = ["运二", "退一", "运一"];
        assert_eq!(hint(&t, &mask), Some("运一"));
        t["state"] = json!({"左":2,"右":4});
        assert_eq!(hint(&t, &mask), Some("退一"));
        assert!(hint(&t, &["运一", "运二"]).is_none());
        t["state"] = json!({"左":6,"右":0});
        assert!(hint(&t, &mask).is_none());
        t["remaining"] = json!(2);
        assert!(hint(&t, &mask).is_some());
        t["state"]["右"] = json!(1);
        assert!(hint(&t, &mask).is_none());
        t["state"]["左"] = Value::Null;
        assert!(hint(&t, &mask).is_none());
    }
}
