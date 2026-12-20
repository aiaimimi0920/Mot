//! Compare the actual choice with explicit strings of at most four presses.
//! No calls to the planner's settlement, masks, or visited-state machinery
//! in the reference calculation.
use super::{declared, feedback, PanelProjection, PlanKind, Risk};
use serde_json::json;

struct Puzzle {
    fast: i64,
    precise: i64,
    steady: i64,
    gate: i64,
    target: i64,
    end: u32,
}

impl Puzzle {
    fn wins(&self, sequence: &[usize], drift: bool) -> bool {
        let (mut x, mut y) = (6, 6);
        for (i, key) in sequence.iter().enumerate() {
            let in_window = 4 + i as u32 <= self.end;
            match key {
                0 => {
                    x += self.fast;
                    y += 1 + i64::from(drift && in_window);
                }
                1 if y <= self.gate => {
                    x += self.precise;
                    y += 2;
                }
                2 => x += self.steady,
                _ => return false,
            }
            if in_window && y > 8 {
                return false;
            }
            if x == self.target && y == 8 {
                return true;
            }
        }
        false
    }

    fn compare(&self, strings: &[Vec<usize>]) -> usize {
        let rule=format!("多表目标：X={}，Y=8。按键效果：甲（X+{}，Y+1）；乙（X+{}，Y+2）；丙（X+{}，Y+0）。按键前提：乙（Y=0至{}）。拍末限制：第1至{}拍Y=0至8。读数不得为负。",self.target,self.fast,self.precise,self.steady,self.gate,self.end);
        let names = ["甲", "乙", "丙"];
        let menu = names.map(String::from);
        let before =
            declared::parse(&json!({"state":{"X":6-self.fast,"Y":4},"turn":2}), &rule).unwrap();
        let now = declared::parse(&json!({"state":{"X":6,"Y":6},"turn":3}), &rule).unwrap();
        let panel = PanelProjection::read(&now, &menu).unwrap();
        let residual = PanelProjection::read(&before, &menu)
            .unwrap()
            .residual(&panel, "甲")
            .unwrap();
        let normal = strings.iter().find(|s| self.wins(s, false));
        let shared = strings
            .iter()
            .find(|s| self.wins(s, false) && self.wins(s, true));
        let recovery = strings
            .iter()
            .find(|s| s[0] == 0 && !s[1..].contains(&0) && self.wins(s, true));
        let mut rechecks = 0;
        for left in 1..=4 {
            let nominal = now.route(&menu, &[], left);
            let public = normal.filter(|s| s.len() <= left as usize);
            assert_eq!(
                nominal.map(|r| (r.first, r.turns)),
                public.map(|s| (names[s[0]], s.len() as i64))
            );
            let (Some(route), Some(public)) = (nominal, public) else {
                continue;
            };
            for newly_detected in [true, false] {
                let risk = Risk {
                    button: "甲",
                    residual,
                    excluded: vec![],
                    newly_detected,
                };
                let got = feedback::choose(&now, &menu, left, route, &risk)
                    .map(|(r, k)| (k, r.first, r.turns));
                let expected = shared.filter(|s| s.len() <= left as usize).map(|safe| {
                    if public[0] == safe[0] && public.len() == safe.len() {
                        (PlanKind::Declared, names[safe[0]], safe.len() as i64)
                    } else if public[0] == 0
                        && safe[0] != 0
                        && public.len() < safe.len()
                        && recovery.is_some_and(|s| {
                            s.len() < safe.len() || newly_detected && s.len() == safe.len()
                        })
                    {
                        rechecks += 1;
                        (PlanKind::Recheck, "甲", public.len() as i64)
                    } else {
                        (PlanKind::Detour, names[safe[0]], safe.len() as i64)
                    }
                });
                assert_eq!(got, expected, "{rule} left={left} new={newly_detected}");
            }
        }
        rechecks
    }
}

#[test]
fn feedback_keeps_the_worst_case_within_the_original_cost() {
    let strings: Vec<Vec<usize>> = (1..=4)
        .flat_map(|len| {
            (0..3usize.pow(len))
                .map(move |n| (0..len).rev().map(|pos| n / 3usize.pow(pos) % 3).collect())
        })
        .collect();
    let mut rechecks = 0;
    for fast in [2, 3] {
        for precise in 1..=4 {
            for steady in [1, 2] {
                for gate in [6, 7, 8] {
                    for target in 9..=12 {
                        for end in [4, 7] {
                            rechecks += Puzzle {
                                fast,
                                precise,
                                steady,
                                gate,
                                target,
                                end,
                            }
                            .compare(&strings);
                        }
                    }
                }
            }
        }
    }
    assert!(rechecks > 0);
}
