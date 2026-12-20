//! Counterfactuals from adjacent, settled public readings. The result is
//! deliberately text only: it is not a decision, action model or ticket.
use super::{meter, HORIZON};
use crate::field_hint::{finish, transfer};
use serde_json::Value;
mod rank;

type Point = (i64, i64);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Mix(Point),
    Platform(i64, i64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Estimate {
    at: Point,
    target: Target,
}

// Only the first conditional result survives until the next observation.
// No suffix, ranking score, permission or user-facing text is carried over.
#[derive(Clone, Copy)]
pub(crate) struct Forecast {
    first: &'static str,
    next: Point,
    compared: bool,
}

impl Forecast {
    fn check(self, pressed: &str, at: Point) -> (Option<&'static str>, String) {
        let first = self.first;
        if pressed == first && self.next == at {
            return (Some(first), format!("上拍「{first}」的读数吻合。"));
        }
        if pressed != first && self.compared {
            return (
                None,
                format!("这拍按了「{pressed}」，没有验证上拍的「{first}」，按实测重算。"),
            );
        }
        (None, String::new())
    }
}

impl Estimate {
    pub(crate) fn read(t: &Value) -> Option<Self> {
        let text = t["objective"].as_str()?;
        if let Some((lo, hi)) = transfer::platform(text) {
            return Some(Self {
                at: (transfer::grounded_force(t)?, 0),
                target: Target::Platform(lo, hi),
            });
        }
        let order = finish::order(text)?;
        let at = (meter(t, "水")?, meter(t, "色素")?);
        // Other public variables could qualify an otherwise identical dose.
        if t["state"].as_object()?.len() != 3
            || meter(t, "封缸")? != 0
            || at.0 > order.0
            || at.1 > order.1
        {
            return None;
        }
        Some(Self {
            at,
            target: Target::Mix(order),
        })
    }

    fn buttons(self) -> (&'static [&'static str], &'static str) {
        match self.target {
            Target::Mix(_) => (&["底液", "浓浆"], "封缸"),
            Target::Platform(..) => (&["蓄力", "微调", "小幅调整"], "起跳"),
        }
    }

    // Both endpoints were bounded to 0..=999. Do not learn a dose for a
    // finisher or an unmodelled control, or compare across such a press.
    pub(crate) fn delta(self, before: Self, button: &str) -> Option<Point> {
        self.buttons()
            .0
            .contains(&button)
            .then_some((self.at.0 - before.at.0, self.at.1 - before.at.1))
    }

    fn ready(self, state: Point) -> bool {
        match self.target {
            Target::Mix(order) => state == order,
            Target::Platform(lo, hi) => (lo..=hi).contains(&state.0),
        }
    }

    // Consider only monotone paths. No speculation about undo, overshoot,
    // or the legality of a button that might become available later.
    fn advance(self, (x, y): Point, (dx, dy): Point) -> Option<Point> {
        let next = (x + dx, y + dy);
        let viable = match self.target {
            Target::Mix((w, p)) => dx >= 0 && dy >= 0 && next.0 <= w && next.1 <= p,
            Target::Platform(lo, hi) => {
                (x < lo && dx > 0 && next.0 <= hi) || (x > hi && dx < 0 && next.0 >= lo)
            }
        };
        viable.then_some(next)
    }

    fn readings(self, (x, y): Point) -> String {
        match self.target {
            Target::Mix(_) => format!("水 {x}、色素 {y}"),
            Target::Platform(..) => format!("力度 {x}"),
        }
    }

    pub(crate) fn mismatch(
        self,
        name: &str,
        actual: Point,
        previous: Option<(Point, usize)>,
    ) -> String {
        let before = (self.at.0 - actual.0, self.at.1 - actual.1);
        let now = self.readings(self.at);
        if let Some((prior, count)) = previous {
            if let Some(predicted) = self.advance(before, prior) {
                return format!(
                    "照前 {count} 次「{name}」的整拍变化推算应为{}，实际为{now}。已停止用它估算。",
                    self.readings(predicted)
                );
            }
        }
        format!("「{name}」的整拍净变化不一致，需要重新观察。当前{now}。")
    }

    // History supplies only corroborated vectors from one continuous segment.
    pub(crate) fn report(
        self,
        rows: &[(&str, Point, usize)],
        legal: &[String],
        remaining: u64,
        relearned: bool,
        prior: Option<(Forecast, &str)>,
    ) -> Option<(String, Option<Forecast>)> {
        let (names, finish) = self.buttons();
        if self.ready(self.at) || !legal.iter().any(|s| s == finish) {
            return None;
        }
        let (verified, review) = prior
            .map(|(forecast, pressed)| forecast.check(pressed, self.at))
            .unwrap_or_default();
        let routes = if remaining >= 2 {
            let mut edges = Vec::new();
            for &name in names {
                if !legal.iter().any(|a| a == name) {
                    continue;
                }
                if let Some(&(_, net, count)) = rows.iter().find(|row| row.0 == name) {
                    edges.push((name, net, count));
                }
            }
            rank::ranked(self, &edges, legal, remaining, verified)
        } else {
            Vec::new()
        };
        let Some(route) = routes.first() else {
            return (!review.is_empty()).then(|| {
                (
                    format!("{review}按当前证据和剩余回合已推不出完整路线，暂停估算。"),
                    None,
                )
            });
        };
        let name = route.first;
        // Contrast against repeating the verified button, even if it is
        // now third or no longer a feasible first step.
        let comparison = match verified {
            Some(old) if old != name => match routes.iter().find(|r| r.first == old) {
                Some(other) => format!("这拍改看「{name}」。{}", route.compare(other)),
                None => format!("再按「{old}」已推不出完整路线。"),
            },
            Some(_) if routes.len() > 1 => {
                format!("仍选「{name}」开头。{}", route.compare(&routes[1]))
            }
            _ => routes
                .get(1)
                .map(|other| route.compare(other))
                .unwrap_or_default(),
        };
        let count = route.count;
        let next = self.readings(route.next);
        let lead = if relearned {
            "按新读数恢复估算。"
        } else {
            ""
        };
        let note = format!(
            "{review}{lead}最近「{name}」{count} 次整拍净变化相同（含环境）。若各步仍照旧，以「{name}」开头，下一拍预计为{next}，共需 {} 拍调整，另留 1 拍「{finish}」。{comparison}还要核对实际读数。", route.turns
        );
        Some((
            note,
            Some(Forecast {
                first: name,
                next: route.next,
                compared: routes.len() > 1,
            }),
        ))
    }
}
