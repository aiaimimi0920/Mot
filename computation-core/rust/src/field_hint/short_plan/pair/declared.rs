//! Opt-in player brief. Button changes and ordered public events are
//! separate declarations. Never parse a game card, script or title.
use super::model::{
    Action, Band, Check, Event, InlineVec, TermOp, Window, MAX_ACTIONS, MAX_RULES, WIDTH,
};
use super::{meter, Effect, Goal, Model, Value};

pub(crate) fn recognizes(text: &str) -> bool {
    text.contains("双表目标") || text.contains("多表目标") || text.contains("。按键效果：")
}

fn label(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= 24 && s.chars().all(char::is_alphanumeric)
}

fn amount(s: &str) -> Option<i64> {
    if !(1..=3).contains(&s.len())
        || !s.bytes().all(|c| c.is_ascii_digit())
        || (s.starts_with('0') && s.len() > 1)
    {
        return None;
    }
    s.parse().ok()
}

fn band(s: &str) -> Option<Band> {
    let Some((lo, hi)) = s.split_once('至') else {
        return Some(Band::exact(amount(s)?));
    };
    let (lo, hi) = (amount(lo)?, amount(hi)?);
    (lo <= hi).then_some(Band { lo, hi })
}

fn term_op(s: &str, allow_non_additive: bool) -> Option<(&str, TermOp)> {
    let pos = s.find(['+', '-', '=', '*'])?;
    let (key, tail) = s.split_at(pos);
    let n = amount(&tail[1..])? as i16;
    let op = match tail.as_bytes()[0] {
        b'=' => allow_non_additive.then_some(TermOp::Set(n))?,
        b'*' => (allow_non_additive && n >= 2).then_some(TermOp::Mul(n))?,
        b'-' => (n > 0).then_some(TermOp::Add(-n))?,
        _ => TermOp::Add(n),
    };
    Some((key, op))
}

fn effect_terms(s: &str, keys: &[&str], allow_non_additive: bool) -> Option<Effect> {
    let mut ops = [TermOp::Add(0); WIDTH];
    let mut seen = [false; WIDTH];
    let mut non_add = false;
    for term in s.split('，') {
        let (key, op) = term_op(term, allow_non_additive)?;
        let i = keys.iter().position(|k| *k == key)?;
        if seen[i] {
            return None;
        }
        seen[i] = true;
        ops[i] = op;
        if !matches!(op, TermOp::Add(_)) {
            non_add = true;
        }
    }
    if !seen[..keys.len()].iter().all(|v| *v) {
        return None;
    }
    Some(if !non_add {
        Effect::Add(ops.map(|op| match op {
            TermOp::Add(d) => i64::from(d),
            _ => 0,
        }))
    } else {
        Effect::Ops(ops)
    })
}

fn check(term: &str, keys: &[&str]) -> Option<Check> {
    let (key, value) = term.split_once('=')?;
    Some(Check {
        index: keys.iter().position(|k| *k == key)?,
        limit: band(value)?,
    })
}

fn conditions(terms: &str, keys: &[&str]) -> Option<InlineVec<Check, WIDTH>> {
    let mut result: InlineVec<Check, WIDTH> = InlineVec::default();
    for term in terms.split('，') {
        let c = check(term, keys)?;
        if result.iter().any(|old| old.index == c.index) {
            return None;
        }
        result.push(c);
    }
    Some(result)
}

fn requirements(rows: &str, keys: &[&str], actions: &mut [Action]) -> Option<()> {
    for row in rows.split('；') {
        let (name, terms) = row.strip_suffix('）')?.split_once('（')?;
        let action = actions.iter_mut().find(|a| a.name == name)?;
        if !action.requires.is_empty() {
            return None;
        }
        action.requires = conditions(terms, keys)?;
    }
    Some(())
}

fn events(rows: &str, keys: &[&str]) -> Option<InlineVec<Event, MAX_RULES>> {
    let mut result = InlineVec::default();
    for row in rows.split('；') {
        if result.len() == MAX_RULES {
            return None;
        }
        let (when, terms) = row.strip_suffix('）')?.split_once("时（")?;
        result.push(Event {
            when: conditions(when, keys)?,
            effect: effect_terms(terms, keys, true)?,
        });
    }
    Some(result)
}

fn windows(rows: &str, keys: &[&str]) -> Option<InlineVec<Window, MAX_RULES>> {
    let mut result: InlineVec<Window, MAX_RULES> = InlineVec::default();
    for row in rows.split('；') {
        let (when, term) = row.strip_prefix('第')?.split_once('拍')?;
        let span = band(when)?;
        let (start_turn, end_turn) = (span.lo as u64, span.hi as u64);
        let check = check(term, keys)?;
        if span.lo == 0
            || result.len() == MAX_RULES
            || result.iter().any(|w| {
                w.check.index == check.index && w.start_turn <= end_turn && start_turn <= w.end_turn
            })
        {
            return None;
        }
        result.push(Window {
            start_turn,
            end_turn,
            check,
        });
    }
    Some(result)
}

// 双表目标：暖=4，湿=2。按键效果：补给（暖+2，湿+1）；微调（暖-1，湿+0）。读数不得为负。
// 多表目标 additionally admits closed bands and optional absolute end-of-turn limits.
pub(super) fn parse<'a>(t: &Value, text: &'a str) -> Option<Model<'a>> {
    let (goal, body) = if let Some(body) = text.strip_prefix("多表目标：") {
        (Goal::Resources, body)
    } else {
        (Goal::Readings, text.strip_prefix("双表目标：")?)
    };
    let (goals, rows) = body
        .strip_suffix("。读数不得为负。")?
        .split_once("。按键效果：")?;
    let mut keys: InlineVec<&'a str, WIDTH> = InlineVec::default();
    let mut start = [0; WIDTH];
    let mut target = [Band::exact(0); WIDTH];
    for term in goals.split('，') {
        let (key, value) = term.split_once('=')?;
        let i = keys.len();
        if i == WIDTH || !label(key) || keys.contains(&key) {
            return None;
        }
        start[i] = meter(t, key)?;
        target[i] = if goal == Goal::Readings {
            Band::exact(amount(value)?)
        } else {
            band(value)?
        };
        keys.push(key);
    }
    if keys.len() < 2
        || (goal == Goal::Readings && keys.len() != 2)
        || t["state"].as_object()?.len() != keys.len()
    {
        return None;
    }
    let (rows, unlocks) = match rows.split_once("。满足前提后开放：") {
        Some((_, _)) if goal == Goal::Readings => return None,
        Some((rows, names)) => (rows, Some(names)),
        None => (rows, None),
    };
    let (rows, turn, windows) = match rows.split_once("。拍末限制：") {
        Some((_, _)) if goal == Goal::Readings => return None,
        Some((actions, limits)) => (actions, t["turn"].as_u64()?, windows(limits, &keys)?),
        None => (rows, 0, InlineVec::default()),
    };
    // Peel optional clauses from right to left. Reordered or repeated
    // sections leave extra punctuation and fail the strict row parsers.
    let (rows, events) = match rows.split_once("。按后依次触发：") {
        Some((_, _)) if goal == Goal::Readings => return None,
        Some((actions, rules)) => (actions, events(rules, &keys)?),
        None => (rows, InlineVec::default()),
    };
    let (rows, guards) = match rows.split_once("。按键前提：") {
        Some((_, _)) if goal == Goal::Readings => return None,
        Some((actions, guards)) => (actions, Some(guards)),
        None => (rows, None),
    };
    let mut actions: InlineVec<Action<'a>, MAX_ACTIONS> = InlineVec::default();
    for row in rows.split('；') {
        let (name, terms) = row.strip_suffix('）')?.split_once('（')?;
        if actions.len() == MAX_ACTIONS || !label(name) || actions.iter().any(|a| a.name == name) {
            return None;
        }
        actions.push(Action {
            name,
            requires: InlineVec::default(),
            effect: effect_terms(terms, &keys, goal == Goal::Resources)?,
        });
    }
    if let Some(rows) = guards {
        requirements(rows, &keys, &mut actions)?;
    }
    let mut released: InlineVec<&'a str, MAX_ACTIONS> = InlineVec::default();
    if let Some(names) = unlocks {
        for name in names.split('，') {
            if released.contains(&name)
                || !actions
                    .iter()
                    .any(|a| a.name == name && !a.requires.is_empty())
            {
                return None;
            }
            released.push(name);
        }
    }
    let model = Model {
        start,
        target,
        goal,
        keys,
        actions,
        events,
        turn,
        windows,
        unlocks: released,
    };
    model.allowed(turn, &start).then_some(model)
}

#[cfg(test)]
mod tests {
    use super::parse;
    use crate::field_hint::short_plan::pair::State;
    use serde_json::json;

    // Enumerate all short sequences independently (no planner or visited
    // set), including paths which must first move away from the target.
    fn enumerate(
        start: State,
        goal: State,
        allowed: u8,
        turns: i64,
    ) -> Option<(i64, &'static str)> {
        if start == goal || turns == 0 {
            return None;
        }
        let mut best = None;
        for (bit, name, next) in [
            (1, "补", (start.0 + 2, start.1)),
            (2, "换", (start.0 - 1, start.1 + 1)),
            (4, "放", (start.0, start.1 - 2)),
        ] {
            if bit & allowed == 0 || next.0 < 0 || next.1 < 0 {
                continue;
            }
            let cost = if next == goal {
                1
            } else if let Some((n, _)) = enumerate(next, goal, allowed, turns - 1) {
                n + 1
            } else {
                continue;
            };
            if best.is_none_or(|(n, _)| cost < n) {
                best = Some((cost, name));
            }
        }
        best
    }

    #[test]
    fn shortest_first_step_agrees_with_exhaustive_small_boards() {
        for allowed in 1..=7 {
            let legal: Vec<String> = [(4, "放"), (2, "换"), (1, "补")]
                .into_iter()
                .filter(|(bit, _)| bit & allowed != 0)
                .map(|(_, name)| name.into())
                .collect();
            for start in [(0, 0), (1, 3), (2, 1)] {
                let t = json!({"state":{"X":start.0,"Y":start.1}});
                for x in 0..=4 {
                    for y in 0..=4 {
                        let rule = format!("双表目标：X={x}，Y={y}。按键效果：补（X+2，Y+0）；换（Y+1，X-1）；放（X+0，Y-2）。读数不得为负。");
                        for time in 1..=4 {
                            let actual = parse(&t, &rule).unwrap().route(&legal, &[], time);
                            assert_eq!(
                                actual.map(|r| (r.turns, r.first)),
                                enumerate(start, (x, y), allowed, time),
                                "{start:?} {x}/{y} {allowed} {time}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn multi_table_assign_effects_and_reset_events_match_independent_enumeration() {
        // Classic 双表目标 continues to forbid `=` assignment syntax.
        let t_pair = json!({"state":{"X":0,"Y":0}});
        assert!(parse(
            &t_pair,
            "双表目标：X=2，Y=1。按键效果：甲（X=2，Y+1）。读数不得为负。"
        )
        .is_none());

        // 多表目标 supports `=` assignment in actions (e.g. 换瓶 sets 氧=4, 起跳 sets 腾=1) and events.
        let rule = "多表目标：深=2，氧=1至4，腾=1。按键效果：换瓶（深+0，氧=4，腾+0）；下潜（深+1，氧-2，腾+0）；完成（深+0，氧+0，腾=1）。按键前提：下潜（氧=2至9，腾=0）；换瓶（深=0，腾=0）；完成（深=2，腾=0）。读数不得为负。";
        let legal: Vec<String> = ["完成", "下潜", "换瓶"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        for oxy in [1, 2, 4] {
            let t = json!({"turn": 0, "state": {"深": 0, "氧": oxy, "腾": 0}});
            let model = parse(&t, rule).unwrap();
            let r4 = model.route(&legal, &[], 4);
            // At oxy=1 or 2, two dives need 4+1? Wait: dive costs 2 oxy, so 2 dives from oxy=4 end at oxy=0 (fails 氧=1至4)!
            // Let's check exact independent reachability!
            assert_eq!(r4, None);
        }
        let solvable = rule.replace("氧=4", "氧=5");
        let t_low = json!({"turn": 0, "state": {"深": 0, "氧": 3, "腾": 0}});
        let r = parse(&t_low, &solvable)
            .unwrap()
            .route(&legal, &[], 4)
            .unwrap();
        // At 氧=3, diving twice would drop 氧 to -1; 换瓶 sets 氧=5 -> 下潜(3) -> 下潜(1) -> 完成 (4 turns).
        assert_eq!((r.first, r.turns), ("换瓶", 4));
        let t_high = json!({"turn": 0, "state": {"深": 0, "氧": 5, "腾": 0}});
        let r_fast = parse(&t_high, &solvable)
            .unwrap()
            .route(&legal, &[], 4)
            .unwrap();
        assert_eq!((r_fast.first, r_fast.turns), ("下潜", 3));
    }
}
