use super::additive::{commuting, shortest};
use super::model::{Action, Band, Check, Effect, Readings};
use super::{search, Goal, Model};

// A small complete reference with reversible moves and overlapping effects.
// It explores permutations and merges only by reading, not by button count.
#[test]
fn additive_halves_preserve_first_choice_and_minimum_for_even_and_odd_budgets() {
    let moves = [
        ("横", [2, -1, 0, 0]),
        ("竖", [-1, 2, 0, 0]),
        ("退", [-1, -1, 0, 0]),
        ("平", [1, 1, 0, 0]),
        ("右", [2, 0, 0, 0]),
    ];
    let legal: Vec<_> = moves.iter().rev().map(|m| m.0.to_owned()).collect();
    let start = [32, 32, 0, 0];
    for time in 7..=12 {
        for x in [21, 28, 32, 41, 47, 54] {
            for y in [20, 32, 38, 51] {
                for width in [0, 3] {
                    let target = [
                        Band {
                            lo: x,
                            hi: x + width,
                        },
                        Band::exact(y),
                        Band::exact(0),
                        Band::exact(0),
                    ];
                    let reference = search::shortest(
                        start,
                        time,
                        &legal,
                        |v| (x..=x + width).contains(&v[0]) && v[1] == y,
                        |v| moves.map(|(key, d)| (key, [v[0] + d[0], v[1] + d[1], 0, 0])),
                    );
                    assert_eq!(
                        shortest(start, target, &moves, time),
                        reference,
                        "{time} {x} {y} {width}"
                    );
                }
            }
        }
    }
}

#[test]
fn high_branching_uses_only_permitted_keys_without_raising_the_state_limit() {
    let mut model = Model::pair((100, 100), (118, 117), Goal::Resources, vec![]);
    model.start = [100; 4];
    model.target = [118, 117, 101, 101].map(Band::exact);
    let legal = ["a", "b", "c", "d", "e", "f", "g", "h"].map(String::from);
    for (i, key) in legal.iter().enumerate() {
        let mut delta: Readings = [0; 4];
        delta[i / 2] = if i % 2 == 0 { 1 } else { 8 };
        model.actions.push(Action {
            name: key,
            requires: Default::default(),
            effect: Effect::Add(delta),
        });
    }
    let old = search::shortest(
        model.start,
        9,
        &legal,
        |v| model.finished(&v),
        |v| {
            model
                .actions
                .iter()
                .map(move |a| (a.name, a.effect.apply(v).unwrap()))
        },
    );
    assert!(old.is_none());
    assert_eq!(
        model.route(&legal, &[], 9),
        Some(search::Route {
            first: "a",
            turns: 9
        })
    );
    assert!(model.route(&legal, &[], 8).is_none());
    assert!(model.route(&legal[1..], &[], 12).is_none());
    assert!(model.route(&legal, &["c"], 12).is_none());

    let eligible = |m: &Model, start| {
        commuting(start, m.target, &m.actions.iter().collect::<Vec<_>>(), 12).is_some()
    };
    assert!(eligible(&model, model.start));
    // An upper-bound overshoot cannot be undone by this all-positive menu.
    model.start = [904; 4];
    model.target = [922, 921, 905, 905].map(Band::exact);
    assert!(eligible(&model, model.start));
    assert_eq!(model.route(&legal, &[], 12).unwrap().turns, 9);
    model.actions[1].requires.push(Check {
        index: 0,
        limit: Band::exact(100),
    });
    assert!(!eligible(&model, model.start));
    model.actions[1].requires.clear();
    model.actions[1].effect = Effect::Flip(1, 0);
    assert!(!eligible(&model, model.start));
    model.actions[1].effect = Effect::Add([-9, 0, 0, 0]);
    model.start[0] = 0;
    model.target[0] = Band::exact(1);
    assert!(!eligible(&model, model.start));
}

#[test]
fn return_exactly_at_deadline_requires_order_even_if_the_final_sum_fits() {
    let legal = ["退", "进", "甲", "乙", "丙"].map(String::from);
    for (edge, sign) in [(0, 1), (999, -1)] {
        let mut model = Model::pair(
            (edge, 0),
            (edge + sign * 47, 0),
            Goal::Resources,
            vec![
                ("退", Effect::Add([-sign, 0, 0, 0])),
                ("进", Effect::Add([6 * sign, 0, 0, 0])),
                ("甲", Effect::Add([0, 1, 0, 0])),
                ("乙", Effect::Add([0, 2, 0, 0])),
                ("丙", Effect::Add([0, 3, 0, 0])),
            ],
        );
        let actions = model.actions.iter().collect::<Vec<_>>();
        // The first listed move would cross the edge; all eight subsequent
        // moves could bring the sum back. Only the opposite first step is legal.
        assert!(commuting(model.start, model.target, &actions, 9).is_none());
        assert_eq!(
            model.route(&legal, &[], 9),
            Some(search::Route {
                first: "进",
                turns: 9
            })
        );
        assert!(model.route(&legal, &["进"], 9).is_none());
        // Use the nearest endpoint of a band. Moving it a single unit
        // farther makes any out-of-range completion require a tenth turn.
        let at = |d| edge + sign * d;
        model.target[0] = Band {
            lo: at(47).min(at(51)),
            hi: at(47).max(at(51)),
        };
        assert!(commuting(model.start, model.target, &actions, 9).is_none());
        model.target[0] = Band {
            lo: at(48).min(at(51)),
            hi: at(48).max(at(51)),
        };
        assert!(commuting(model.start, model.target, &actions, 9).is_some());
        assert_eq!(model.route(&legal, &[], 9).unwrap().turns, 8);
    }
}

#[test]
fn boundary_routes_match_ordered_search_including_first_button_ties() {
    for (edge, sign) in [(0, 1), (999, -1)] {
        let mut model = Model::pair(
            (edge, 20),
            (edge, 20),
            Goal::Resources,
            vec![
                ("扣", Effect::Add([-sign, -1, 0, 0])),
                ("补", Effect::Add([3 * sign, 1, 0, 0])),
                ("换", Effect::Add([2 * sign, -1, 0, 0])),
                ("降", Effect::Add([0, -2, 0, 0])),
                ("平", Effect::Add([3 * sign, 0, 0, 0])),
            ],
        );
        let legal = ["平", "降", "换", "补", "扣"].map(String::from);
        for time in 7..=12 {
            for gap in [0, 1, 4, 9] {
                model.start[0] = edge + gap * sign;
                for distance in [0, 2, 8, 17, 24, 29, 33, 38] {
                    let x = edge + distance * sign;
                    let y = x + 2 * sign;
                    model.target[0] = Band {
                        lo: x.min(y),
                        hi: x.max(y),
                    };
                    model.target[1] = Band::exact(19);
                    let expected = search::shortest(
                        model.start,
                        time,
                        &legal,
                        |v| model.finished(&v),
                        |v| {
                            model
                                .actions
                                .iter()
                                .filter_map(move |a| a.effect.apply(v).map(|next| (a.name, next)))
                        },
                    );
                    assert_eq!(
                        model.route(&legal, &[], time),
                        expected,
                        "edge={edge} gap={gap} distance={distance} time={time}"
                    );
                }
            }
        }
    }
}

#[test]
fn root_envelope_and_stack_hash_bfs_match_unpruned_search_across_conditional_models() {
    use super::model::{Event, InlineVec, TermOp, Window};

    let legal = ["甲", "乙", "丙", "丁", "戊"].map(String::from);
    let mut checked = 0usize;

    // 1. Conditional events + action guards + negative drifts + L1-coupled & per-axis bounds:
    for sx in [0, 3, 6] {
        for sy in [0, 4] {
            for tx in [0, 3, 7, 15, 28] {
                for ty in [0, 4, 9, 20] {
                    for tz in [0, 2, 8] {
                        for time in [1, 3, 6, 9, 12] {
                            let mut model = Model {
                                start: [sx, sy, 0, 0],
                                target: [
                                    Band { lo: tx, hi: tx + 1 },
                                    Band::exact(ty),
                                    Band::exact(tz),
                                    Band::exact(0),
                                ],
                                goal: Goal::Resources,
                                keys: InlineVec::default(),
                                actions: InlineVec::default(),
                                events: InlineVec::default(),
                                turn: 0,
                                windows: InlineVec::default(),
                                unlocks: InlineVec::default(),
                            };
                            model.actions.push(Action {
                                name: "甲",
                                requires: InlineVec::default(),
                                effect: Effect::Add([2, 1, 0, 0]),
                            });
                            model.actions.push(Action {
                                name: "乙",
                                requires: InlineVec::default(),
                                effect: Effect::Add([-1, 2, 1, 0]),
                            });
                            let mut req_c = InlineVec::default();
                            req_c.push(Check {
                                index: 0,
                                limit: Band { lo: 2, hi: 99 },
                            });
                            model.actions.push(Action {
                                name: "丙",
                                requires: req_c,
                                effect: Effect::Add([0, -1, 2, 0]),
                            });
                            model.actions.push(Action {
                                name: "丁",
                                requires: InlineVec::default(),
                                effect: Effect::Add([-1, -1, 0, 0]),
                            });
                            let mut ev_when = InlineVec::default();
                            ev_when.push(Check {
                                index: 1,
                                limit: Band { lo: 5, hi: 99 },
                            });
                            model.events.push(Event {
                                when: ev_when,
                                effect: Effect::Add([1, -1, 0, 0]),
                            });

                            let m = &model;
                            let reference = search::shortest(
                                m.start,
                                time,
                                &legal[..4],
                                |v| m.finished(&v),
                                |v| {
                                    m.actions.iter().filter_map(move |a| {
                                        m.settle(a, v).map(|(next, _)| (a.name, next))
                                    })
                                },
                            );
                            assert_eq!(
                                model.route(&legal[..4], &[], time),
                                reference,
                                "start=[{sx},{sy}] target=[{tx},{ty},{tz}] time={time}"
                            );
                            checked += 1;
                        }
                    }
                }
            }
        }
    }

    // 2. Mixed non-additive (`Set` / `Mul`) axis alongside additive axes + turn windows:
    for start_x in [0, 1, 2] {
        for goal_x in [4, 8, 12] {
            for goal_y in [2, 6, 15] {
                for time in [1, 2, 4, 6] {
                    let mut model = Model {
                        start: [start_x, 0, 0, 0],
                        target: [
                            Band::exact(goal_x),
                            Band::exact(goal_y),
                            Band::exact(0),
                            Band::exact(0),
                        ],
                        goal: Goal::Resources,
                        keys: InlineVec::default(),
                        actions: InlineVec::default(),
                        events: InlineVec::default(),
                        turn: 0,
                        windows: InlineVec::default(),
                        unlocks: InlineVec::default(),
                    };
                    model.actions.push(Action {
                        name: "甲",
                        requires: InlineVec::default(),
                        effect: Effect::Ops([
                            TermOp::Mul(2),
                            TermOp::Add(1),
                            TermOp::Add(0),
                            TermOp::Add(0),
                        ]),
                    });
                    model.actions.push(Action {
                        name: "乙",
                        requires: InlineVec::default(),
                        effect: Effect::Ops([
                            TermOp::Set(2),
                            TermOp::Add(2),
                            TermOp::Add(0),
                            TermOp::Add(0),
                        ]),
                    });
                    model.actions.push(Action {
                        name: "戊",
                        requires: InlineVec::default(),
                        effect: Effect::Add([1, 2, 0, 0]),
                    });
                    model.windows.push(Window {
                        start_turn: 2,
                        end_turn: 3,
                        check: Check {
                            index: 1,
                            limit: Band { lo: 1, hi: 99 },
                        },
                    });
                    let end = 3u64;
                    let next_tick = |t: u64| if t < end { (t + 1) as u16 } else { 0 };
                    let m = &model;
                    let reference = search::shortest(
                        (m.start, next_tick(0)),
                        time,
                        &legal,
                        |(v, _)| m.finished(&v),
                        |(v, tick_u16)| {
                            let tick = (tick_u16 != 0).then_some(u64::from(tick_u16));
                            m.actions.iter().filter_map(move |a| {
                                let (settled, _) = m.settle(a, v)?;
                                if tick.is_some_and(|t| !m.allowed(t, &settled)) {
                                    return None;
                                }
                                Some((a.name, (settled, tick.map_or(0, next_tick))))
                            })
                        },
                    );
                    assert_eq!(
                        model.route(&legal, &[], time),
                        reference,
                        "mixed start_x={start_x} goal=({goal_x},{goal_y}) time={time}"
                    );
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, 1_908);
}
