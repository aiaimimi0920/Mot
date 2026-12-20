//! Three public flags per station. An edge can require, set and clear flags.
//! Search is per observation; no pending route, player action or device state
//! is inferred from a previous suggestion.
use super::{budget, meter, Basis, Step};
use serde_json::Value;

const A: u8 = 1;
const B: u8 = 2;
const C: u8 = 4;
// name, required on, required off, becomes on, becomes off.
type Edge = (&'static str, u8, u8, u8, u8);
const STORE: &[Edge] = &[
    ("移顶", 0, A, A, 0),
    ("取底", A, B, B, 0),
    ("复位", A, 0, 0, A),
];
const SEAL: &[Edge] = &[
    ("加衬", 0, A, A, 0),
    ("贴签", 0, B, B, 0),
    ("封签", A | B, C, C, 0),
];
const BRAKE: &[Edge] = &[("刹车", 0, A, A, 0), ("撤挡", A, B, B, 0)];
const BENCH: &[Edge] = &[
    ("验食", 0, A | B, B, 0),
    ("验油", 0, C, A | C, 0),
    ("洗台", A, 0, 0, A),
];

fn first(
    start: u8,
    on: u8,
    off: u8,
    edges: &[Edge],
    time: i64,
    legal: &[String],
) -> Option<&'static str> {
    // Three binary flags give at most eight unique queued states.
    let mut queue = [(0, 0, None); 8];
    queue[0] = (start, 0, None);
    let (mut head, mut tail) = (0, 1);
    let mut seen = [false; 8];
    seen[start as usize] = true;
    while head < tail {
        let (state, depth, first) = queue[head];
        head += 1;
        if state & on == on && state & off == 0 {
            return first;
        }
        if depth == time {
            continue;
        }
        for &(name, pre, forbid, set, clear) in edges {
            if state & pre != pre
                || state & forbid != 0
                || (depth == 0 && !legal.iter().any(|s| s == name))
            {
                continue;
            }
            let next = (state | set) & !clear;
            if !seen[next as usize] {
                seen[next as usize] = true;
                queue[tail] = (next, depth + 1, first.or(Some(name)));
                tail += 1;
            }
        }
    }
    None
}
fn flag(t: &Value, key: &str) -> Option<u8> {
    meter(t, key).filter(|n| *n <= 1).map(|n| n as u8)
}
pub(super) fn plan(t: &Value, text: &str, legal: &[String]) -> Option<Option<Step>> {
    let station = if text.starts_with("下层是订单件") {
        STORE
    } else if text.starts_with("包裹须同时有") {
        SEAL
    } else if text.starts_with("推到坡顶后") {
        BRAKE
    } else if text.starts_with("同一台面先后检验") {
        BENCH
    } else {
        return None;
    };
    Some((|| {
        let time = budget(t)?;
        let model = |start, on, off, basis: Basis| {
            Some((first(start, on, off, station, time, legal)?, basis))
        };
        // Associate only the supported public contracts with physical effects;
        // a changed or incomplete safety clause must not inherit those effects.
        match text {
            "下层是订单件，顶箱只能暂存一个。取件后把顶箱归位。" => {
                let stored = flag(t, "暂存")?;
                if stored == flag(t, "顶箱")? {
                    return None;
                }
                model(stored | flag(t, "订单")? * B, B, A, ("暂存", stored.into()))
            }
            "包裹须同时有标签与内衬。封签不可逆，不合格包裹将被退回。" =>
            {
                if flag(t, "退件")? != 0 || flag(t, "签")? != 0 {
                    return None;
                }
                let label = flag(t, "标签")?;
                model(flag(t, "内衬")? | label * B, C, 0, ("标签", label.into()))
            }
            "推到坡顶后要先刹车再移开挡板；未刹车时松挡会倒滑。" => {
                let brake = flag(t, "刹车")?;
                if flag(t, "滑落")? != 0 || flag(t, "挡板")? != 1 {
                    return None;
                }
                // No public slope length: uniquely permitted approach only;
                // reserve at least two additional turns without predicting arrival.
                if legal.len() == 1 && legal[0] == "推行" {
                    return (time >= 3 && brake == 0).then_some(("推行", ("坡", meter(t, "坡")?)));
                }
                model(brake, B, 0, ("刹车", brake.into()))
            }
            "同一台面先后检验食品和机油。油样污染台面，检验食品时不许残油。" =>
            {
                if flag(t, "串样")? != 0 {
                    return None;
                }
                let dirty = flag(t, "污")?;
                model(
                    dirty | flag(t, "食检")? * B | flag(t, "油检")? * C,
                    B | C,
                    0,
                    ("污", dirty.into()),
                )
            }
            _ => None,
        }
    })())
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
    fn dirty_bench_changes_route_and_costs_one_more_turn() {
        let mut t = json!({"id":"other","title":"其他","objective":"同一台面先后检验食品和机油。油样污染台面，检验食品时不许残油。","remaining":2,"state":{"污":1,"油检":1,"食检":0,"串样":0}});
        let mask = ["验食", "验油", "洗台"];
        assert_eq!(choose(&t, &mask), Some("洗台"));
        t["remaining"] = json!(1);
        assert_eq!(choose(&t, &mask), None);
        t["state"]["污"] = json!(0);
        assert_eq!(choose(&t, &mask), Some("验食"));
        assert_eq!(choose(&t, &["洗台"]), None);
    }
    #[test]
    fn reversible_storage_is_replanned_from_current_flags() {
        let mut t = json!({"objective":"下层是订单件，顶箱只能暂存一个。取件后把顶箱归位。","remaining":3,"state":{"暂存":1,"顶箱":0,"订单":0}});
        let mask = ["复位", "取底", "移顶"];
        assert_eq!(choose(&t, &mask), Some("取底"));
        // Player put the box back before taking the order.
        t["state"]["暂存"] = json!(0);
        t["state"]["顶箱"] = json!(1);
        assert_eq!(choose(&t, &mask), Some("移顶"));
        t["remaining"] = json!(2);
        assert_eq!(choose(&t, &mask), None);
        t["state"]["暂存"] = json!(1);
        assert_eq!(choose(&t, &mask), None);
    }
    #[test]
    fn irreversible_actions_require_current_positive_evidence() {
        let mut t = json!({"objective":"包裹须同时有标签与内衬。封签不可逆，不合格包裹将被退回。","remaining":2,"state":{"内衬":0,"标签":1,"签":0,"退件":0}});
        assert_eq!(choose(&t, &["封签", "加衬"]), Some("加衬"));
        assert_eq!(choose(&t, &["封签"]), None);
        t["state"]["内衬"] = json!(1);
        assert_eq!(choose(&t, &["封签"]), Some("封签"));
        t["state"]["标签"] = Value::Null;
        assert_eq!(choose(&t, &["封签"]), None);
        let mut t = json!({"objective":"推到坡顶后要先刹车再移开挡板；未刹车时松挡会倒滑。","remaining":2,"state":{"刹车":1,"挡板":1,"滑落":0}});
        assert_eq!(choose(&t, &["撤挡", "刹车"]), Some("撤挡"));
        t["state"]["刹车"] = json!(0);
        assert_eq!(choose(&t, &["撤挡", "刹车"]), Some("刹车"));
        assert_eq!(choose(&t, &["撤挡"]), None);
    }
}
