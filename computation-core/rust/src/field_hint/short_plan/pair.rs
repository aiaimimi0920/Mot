//! Public two-position mechanisms. Explore only effects decoded from the brief
//! and current button labels. Return one edge, not a route or a guaranteed win.
use super::{budget, meter, number, Basis, Step};
use crate::field_hint::constraints::digit;
use serde_json::Value;
use std::collections::{HashSet, VecDeque};

type State = (i64, i64);
enum Effect {
    Flip(i64, i64),
    Move(i64),
}
impl Effect {
    fn apply(&self, (l, r): State) -> Option<State> {
        let next = match self {
            Self::Flip(a, b) => (l ^ a, r ^ b),
            Self::Move(n) => (l - n, r + n),
        };
        (next.0 >= 0 && next.1 >= 0).then_some(next)
    }
}
pub(super) fn plan(t: &Value, text: &str, legal: &[String]) -> Option<Option<Step>> {
    let decode = if text.starts_with("双联开关") {
        switches
    } else if text.starts_with("左右仓库存") {
        stores
    } else {
        return None;
    };
    Some((|| {
        let time = budget(t)?;
        let start = (meter(t, "左")?, meter(t, "右")?);
        let (target, actions, basis) = decode(text, start, legal)?;
        let mut queue = VecDeque::from([(start, 0, None)]);
        let mut seen = HashSet::from([start]);
        while let Some((s, depth, first)) = queue.pop_front() {
            if s == target {
                return first.map(|name| (name, basis));
            }
            if depth == time {
                continue;
            }
            for (name, effect) in &actions {
                if let Some(next) = effect.apply(s) {
                    if seen.insert(next) {
                        queue.push_back((next, depth + 1, first.or(Some(*name))));
                    }
                }
            }
        }
        None
    })())
}
type Model = (State, Vec<(&'static str, Effect)>, Basis);
fn side(text: &str) -> Option<(State, &str)> {
    if let Some(t) = text.strip_prefix('左') {
        Some(((1, 0), t))
    } else {
        Some(((0, 1), text.strip_prefix('右')?))
    }
}
fn switches(text: &str, (l, r): State, legal: &[String]) -> Option<Model> {
    let (single, tail) = side(text.strip_prefix("双联开关翻两板，单联只翻")?)?;
    let (target, tail) = side(tail.strip_prefix("板；两板须一明一暗，")?)?;
    if tail != "板亮。" || l > 1 || r > 1 {
        return None;
    }
    let edges = [
        ("双联", Effect::Flip(1, 1)),
        ("单联", Effect::Flip(single.0, single.1)),
    ]
    .into_iter()
    .filter(|(name, _)| legal.iter().any(|s| s == name))
    .collect();
    Some((target, edges, ("左", l)))
}
fn stores(text: &str, (l, r): State, legal: &[String]) -> Option<Model> {
    let (initial_l, tail) = number(text, "左右仓库存为", "和")?;
    let (initial_r, tail) = number(tail, "", "。小车每次从左仓最多运")?;
    let (limit, tail) = number(tail, "", "箱，实现两仓均衡。")?;
    let total = l + r;
    if !tail.is_empty() || limit == 0 || total != initial_l + initial_r || total % 2 != 0 {
        return None;
    }
    // Only supported labels are returned to the caller. The amount is read
    // from the label, not inferred from its position in the legal mask.
    let mut edges = Vec::new();
    for name in ["运一", "运二", "运三", "退一", "退二", "退三"] {
        if !legal.iter().any(|s| s == name) {
            continue;
        }
        let (forward, amount) = if let Some(t) = name.strip_prefix('运') {
            (true, t)
        } else {
            (false, name.strip_prefix('退')?)
        };
        let (n, rest) = digit(amount)?;
        if rest.is_empty() && n <= limit {
            edges.push((name, Effect::Move(if forward { n } else { -n })));
        }
    }
    Some(((total / 2, total / 2), edges, ("左", l)))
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
