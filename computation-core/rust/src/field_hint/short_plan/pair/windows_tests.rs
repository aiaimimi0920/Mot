//! Independent, unpruned sequence enumeration. No model transitions, search
//! keys or parser in the oracle. Try shorter strings first, then brief order.
use super::declared::parse;
use serde_json::json;

type Panel = (i64, i64, i64);

fn enumerate(
    start: Panel,
    turn: u64,
    budget: u32,
    cap: i64,
    floor: i64,
    mask: u8,
) -> Option<(i64, &'static str)> {
    let allowed = |t, (_, heat, energy): Panel| {
        energy >= 0 && (!(2..=3).contains(&t) || heat <= cap) && (t != 3 || energy >= floor)
    };
    let done = |(n, heat, energy): Panel| (3..=4).contains(&n) && heat <= 4 && energy <= 1;
    if !allowed(turn, start) || done(start) {
        return None;
    }
    for n in 1..=budget {
        'candidate: for sequence in 0..3u32.pow(n) {
            let mut s = start;
            for k in 0..n {
                let key = sequence / 3u32.pow(n - k - 1) % 3;
                if mask & (1 << key) == 0 {
                    continue 'candidate;
                }
                s = match key {
                    0 => (s.0 + 2, s.1 + 2, s.2 - 1),
                    1 => (s.0 + 1, s.1, s.2 - 1),
                    _ => s,
                };
                if !allowed(turn + u64::from(k) + 1, s) {
                    continue 'candidate;
                }
                if done(s) {
                    let first = (sequence / 3u32.pow(n - 1)) as usize;
                    return Some((i64::from(k + 1), ["甲", "乙", "丙"][first]));
                }
            }
        }
    }
    None
}

#[test]
fn shortest_legal_route_matches_every_small_timed_sequence() {
    for mask in 1..=7 {
        let legal: Vec<String> = [(4, "丙"), (2, "乙"), (1, "甲")]
            .into_iter()
            .filter(|(bit, _)| bit & mask != 0)
            .map(|(_, key)| key.into())
            .collect();
        for cap in [0, 2, 4] {
            for floor in [0, 2] {
                let rule = format!("多表目标：X=3至4，Y=0至4，Z=0至1。按键效果：甲（X+2，Y+2，Z-1）；乙（Z-1，X+1，Y+0）；丙（Z+0，Y+0，X+0）。拍末限制：第2至3拍Y=0至{cap}；第3拍Z={floor}至3。读数不得为负。");
                for turn in 0..=4 {
                    for s in [(0, 0, 3), (2, 2, 2), (1, 0, 2)] {
                        let t = json!({"turn":turn,"state":{"X":s.0,"Y":s.1,"Z":s.2}});
                        for n in 1..=5 {
                            let got = parse(&t, &rule).and_then(|m| m.route(&legal, &[], n.into()));
                            assert_eq!(
                                got.map(|r| (r.turns, r.first)),
                                enumerate(s, turn, n, cap, floor, mask),
                                "{s:?} turn={turn} budget={n} cap={cap} floor={floor} mask={mask}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn two_to_four_meters_only_and_no_intermediate_wraparound() {
    let legal = ["升".into(), "降".into()];
    for (state, body) in [
        (json!({"X":0}), "X=1。按键效果：升（X+1）"),
        (
            json!({"X":0,"Y":0,"Z":0,"P":0,"Q":0}),
            "X=1，Y=0，Z=0，P=0，Q=0。按键效果：升（X+1，Y+0，Z+0，P+0，Q+0）",
        ),
    ] {
        let rule = format!("多表目标：{body}。读数不得为负。");
        assert!(parse(&json!({"state":state}), &rule).is_none());
    }
    let rule = "多表目标：X=0至1，Y=1。按键效果：升（X+1，Y+1）；降（X-999，Y+0）。拍末限制：第1拍Y=1。读数不得为负。";
    let t = json!({"turn":0,"state":{"X":999,"Y":0}});
    assert!(parse(&t, rule).unwrap().route(&legal, &[], 2).is_none());
    let t = json!({"turn":u64::MAX,"state":{"X":999,"Y":0}});
    assert_eq!(
        parse(&t, rule)
            .unwrap()
            .route(&legal, &[], 2)
            .unwrap()
            .first,
        "降"
    );
}
