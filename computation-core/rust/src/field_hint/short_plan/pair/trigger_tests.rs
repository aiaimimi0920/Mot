//! Reference simulator for a family of conditional puzzles. Enumerate button
//! sequences directly, without the planner's effects, conditions or state keys.
use super::declared::parse;
use serde_json::json;

struct Puzzle {
    fuel: i64,
    limit: i64,
    reversed: bool,
    menu: u8,
}

impl Puzzle {
    fn play(&self, (mut x, mut y): (i64, i64), button: u8, turn: u32) -> Option<(i64, i64)> {
        if self.menu & (1 << button) == 0 {
            return None;
        }
        match button {
            0 if y >= self.fuel && y <= 5 && x <= 3 => {
                x += 2;
                y -= 1;
            }
            1 if y > 0 && y <= 5 => {
                x += 1;
                y -= 1;
            }
            2 if y <= 4 => y += 1,
            _ => return None,
        }
        if self.reversed && y == 0 && x >= 2 {
            x -= 1;
            y += 1;
        }
        if x >= self.limit && y <= 2 {
            x -= 1;
            y += 1;
        }
        if !self.reversed && y == 0 && x >= 2 {
            x -= 1;
            y += 1;
        }
        if turn == 2 && y > 3 {
            return None;
        }
        Some((x, y))
    }

    fn shortest(&self, start: (i64, i64), left: u32) -> Option<(i64, &'static str)> {
        for len in 1..=left {
            'sequence: for code in 0..3u32.pow(len) {
                let mut s = start;
                for turn in 1..=len {
                    let button = (code / 3u32.pow(len - turn) % 3) as u8;
                    let Some(next) = self.play(s, button, turn) else {
                        continue 'sequence;
                    };
                    s = next;
                    if (3..=4).contains(&s.0) && s.1 <= 2 {
                        return Some((
                            turn.into(),
                            ["甲", "乙", "丙"][(code / 3u32.pow(len - 1)) as usize],
                        ));
                    }
                }
            }
        }
        None
    }

    fn compare(&self) {
        let a = format!("X={}至20，Y=0至2时（X-1，Y+1）", self.limit);
        let b = "Y=0，X=2至20时（Y+1，X-1）";
        let events = if self.reversed {
            format!("{b}；{a}")
        } else {
            format!("{a}；{b}")
        };
        let rule=format!("多表目标：X=3至4，Y=0至2。按键效果：甲（X+2，Y-1）；乙（Y-1，X+1）；丙（X+0，Y+1）。按键前提：甲（X=0至3，Y={}至5）；乙（Y=1至5）；丙（Y=0至4）。按后依次触发：{events}。拍末限制：第2拍Y=0至3。读数不得为负。",self.fuel);
        let legal: Vec<String> = [(4, "丙"), (2, "乙"), (1, "甲")]
            .into_iter()
            .filter(|(bit, _)| bit & self.menu != 0)
            .map(|(_, key)| key.into())
            .collect();
        for x in 0..=2 {
            for y in 0..=3 {
                let t = json!({"turn":0,"state":{"X":x,"Y":y}});
                let model = parse(&t, &rule).unwrap();
                for left in 1..=4 {
                    let got = model
                        .route(&legal, &[], left.into())
                        .map(|r| (r.turns, r.first));
                    assert_eq!(
                        got,
                        self.shortest((x, y), left),
                        "{rule} {legal:?} {x}/{y} {left}"
                    );
                }
            }
        }
    }
}

#[test]
fn guarded_sequences_match_independent_simulation() {
    for fuel in [1, 2] {
        for limit in [2, 3, 4] {
            for reversed in [false, true] {
                for menu in 1..=7 {
                    Puzzle {
                        fuel,
                        limit,
                        reversed,
                        menu,
                    }
                    .compare();
                }
            }
        }
    }
}

#[test]
fn invalid_intermediate_effect_cannot_be_repaired_by_a_later_event() {
    let t = json!({"state":{"X":999,"Y":0}});
    for changes in [
        "Y=1时（X+1，Y+0）；Y=1时（X-1，Y+0）",
        "Y=1时（X+0，Y-2）；X=999时（X+0，Y+2）",
    ] {
        let rule=format!("多表目标：X=999，Y=1。按键效果：做（X+0，Y+1）。按后依次触发：{changes}。读数不得为负。");
        assert!(parse(&t, &rule)
            .unwrap()
            .route(&["做".into()], &[], 1)
            .is_none());
    }
}
