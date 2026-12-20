//! Independent, exhaustive button strings. No state merging, planner effects
//! or shared transition functions in the reference calculation.
use super::{declared::parse, PanelProjection};
use serde_json::json;

const NAMES: [&str; 3] = ["甲", "乙", "丙"];

struct Puzzle {
    target: i64,
    cap: i64,
    end: u32,
    gate: i64,
    menu: usize,
}

impl Puzzle {
    fn wins(&self, mut x: i64, mut y: i64, delta: (i64, i64), length: u32, code: u32) -> bool {
        for step in 1..=length {
            let press = (code / 3u32.pow(length - step) % 3) as usize;
            if self.menu & (1 << press) == 0 {
                return false;
            }
            match press {
                0 => {
                    x += 1;
                    y += 1;
                }
                1 if y <= self.gate => x += 1,
                2 if y >= 2 => y -= 2,
                _ => return false,
            }
            if y >= 6 {
                x += 1;
                y -= 2;
            } else if press == 0 && step + 3 <= self.end {
                // Sampled branch: first button, event didn't fire, window open.
                x += delta.0;
                y += delta.1;
            }
            if step + 3 <= self.end && y > self.cap {
                return false;
            }
            if x == self.target && y <= 9 {
                return true;
            }
        }
        false
    }

    fn shortest(&self, x: i64, y: i64, left: u32) -> Option<(i64, &'static str)> {
        for len in 1..=left {
            for code in 0..3u32.pow(len) {
                if self.wins(x, y, (0, 0), len, code) && self.wins(x, y, (x - 3, y - 3), len, code)
                {
                    return Some((len.into(), NAMES[(code / 3u32.pow(len - 1)) as usize]));
                }
            }
        }
        None
    }

    fn compare(&self) {
        let rule=format!("多表目标：X={}，Y=0至9。按键效果：甲（X+1，Y+1）；乙（X+1，Y+0）；丙（X+0，Y-2）。按键前提：乙（Y=0至{}）。按后依次触发：Y=6至20时（X+1，Y-2）。拍末限制：第1至{}拍Y=0至{}。读数不得为负。",self.target,self.gate,self.end,self.cap);
        let legal: Vec<String> = NAMES
            .iter()
            .enumerate()
            .rev()
            .filter(|(i, _)| self.menu & (1 << i) != 0)
            .map(|(_, n)| (*n).into())
            .collect();
        let before = parse(&json!({"turn":2,"state":{"X":2,"Y":2}}), &rule).unwrap();
        let sample = PanelProjection::read(&before, &legal).unwrap();
        for (x, y) in [(3, 4), (3, 2), (4, 3), (2, 3)] {
            let model = parse(&json!({"turn":3,"state":{"X":x,"Y":y}}), &rule).unwrap();
            let now = PanelProjection::read(&model, &legal).unwrap();
            let delta = sample.residual(&now, "甲").unwrap();
            for left in 1..=4 {
                let found = model
                    .paths(&legal, &[], left.into(), [None, Some(("甲", delta))])
                    .map(|r| (r.turns, r.first));
                assert_eq!(
                    found,
                    self.shortest(x, y, left),
                    "{rule} {legal:?} {x}/{y} {left}"
                );
            }
        }
    }
}

#[test]
fn both_scenarios_must_finish_on_the_same_sequence_until_each_wins() {
    for target in [5, 6, 7] {
        for cap in [4, 6] {
            for gate in [3, 5] {
                for end in [4, 7] {
                    for menu in [1, 3, 5, 7] {
                        Puzzle {
                            target,
                            cap,
                            gate,
                            end,
                            menu,
                        }
                        .compare();
                    }
                }
            }
        }
    }
}
