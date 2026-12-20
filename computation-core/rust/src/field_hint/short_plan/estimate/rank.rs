//! Compare conditional paths, not actions. No simulated state enters history.
use super::super::search;
use super::{Estimate, Point, Target, HORIZON};
use std::cmp::Reverse;

type Edge = (&'static str, Point, usize);

pub(super) struct Candidate {
    pub first: &'static str,
    pub next: Point,
    pub count: usize,
    pub turns: i64,
    spare: bool,
    support: usize,
    recoverable: usize,
}

impl Candidate {
    fn key(&self) -> (usize, bool, usize, Reverse<i64>, usize) {
        (
            self.recoverable,
            self.spare,
            self.support,
            Reverse(self.turns),
            self.count,
        )
    }

    pub(super) fn compare(&self, other: &Self) -> String {
        let alt = other.first;
        if self.recoverable != other.recoverable {
            format!(
                "首步读数偏 1 时，按原变化仍能按时达标的情况有 {} 种，换「{alt}」有 {} 种。",
                self.recoverable, other.recoverable
            )
        } else if self.spare != other.spare {
            format!("这条路线还有余量，换「{alt}」就用完回合了。")
        } else if self.support != other.support {
            format!(
                "每种调整至少观察了 {} 次，换「{alt}」开头的路线最少只有 {} 次。",
                self.support, other.support
            )
        } else if self.turns != other.turns {
            format!("比「{alt}」开头少用 {} 拍。", other.turns - self.turns)
        } else if self.count != other.count {
            format!("首步比「{alt}」多观察了 {} 次。", self.count - other.count)
        } else {
            format!("和「{alt}」开头的路线并列。")
        }
    }
}

#[inline]
fn pack_pt((x, y): Point) -> u32 {
    (x as u32) | ((y as u32) << 16)
}

#[inline]
fn unpack_pt(p: u32) -> Point {
    ((p & 0xffff) as i64, (p >> 16) as i64)
}

pub(super) fn ranked(
    model: Estimate,
    edges: &[Edge],
    legal: &[String],
    remaining: u64,
    verified: Option<&str>,
) -> Vec<Candidate> {
    // Reserve one turn each for the first adjustment and the actual finish.
    let tail = remaining.min(HORIZON as u64) as i64 - 2;
    let distance = |start: Point, floor| {
        if model.ready(start) {
            return Some(0);
        }
        search::shortest(
            pack_pt(start),
            tail,
            legal,
            |p| model.ready(unpack_pt(p)),
            |p| {
                let pt = unpack_pt(p);
                edges.iter().filter_map(move |&(name, net, count)| {
                    if count < floor {
                        return None;
                    }
                    Some((name, pack_pt(model.advance(pt, net)?)))
                })
            },
        )
        .map(|r| r.turns)
    };

    // At most three distinct thresholds. For each first move, keep the
    // shortest suffix at each possible minimum evidence level. A well
    // observed first move cannot disguise a weakly observed later one.
    let mut inline = [0; 3];
    let mut overflow;
    let floors = if edges.len() <= inline.len() {
        let values = &mut inline[..edges.len()];
        for (value, edge) in values.iter_mut().zip(edges) {
            *value = edge.2;
        }
        values
    } else {
        overflow = edges.iter().map(|edge| edge.2).collect::<Vec<_>>();
        overflow.as_mut_slice()
    };
    floors.sort_unstable();
    let mut routes = Vec::with_capacity(edges.len());
    for &(first, net, count) in edges {
        let Some(next) = model.advance(model.at, net) else {
            continue;
        };
        let best = floors
            .iter()
            .copied()
            .enumerate()
            .filter(|&(i, n)| n <= count && (i == 0 || floors[i - 1] != n))
            .filter_map(|(_, support)| {
                let turns = 1 + distance(next, support)?;
                Some(Candidate {
                    first,
                    next,
                    count,
                    turns,
                    support,
                    spare: turns as u64 + 1 < remaining,
                    recoverable: 0,
                })
            })
            .max_by_key(Candidate::key);
        if let Some(route) = best {
            routes.push(route);
        }
    }
    if routes.len() < 2 {
        return routes;
    }

    // Change one public gauge by one unit at a time. This is a local
    // sensitivity check, not a probability or permission to keep going
    // after a real mismatch. Corrections can only use corroborated edges.
    let offsets: &[Point] = match model.target {
        Target::Platform(..) => &[(-1, 0), (1, 0)],
        Target::Mix(_) => &[(-1, 0), (1, 0), (0, -1), (0, 1)],
    };
    for route in &mut routes {
        route.recoverable = offsets
            .iter()
            .filter(|&&(dx, dy)| {
                let (x, y) = (route.next.0 + dx, route.next.1 + dy);
                (0..=999).contains(&x) && (0..=999).contains(&y) && distance((x, y), 0).is_some()
            })
            .count();
    }
    // Continuity breaks exact ties only, never a difference in risk,
    // slack, evidence or time. Otherwise keep the canonical button order.
    routes.sort_by_key(|r| Reverse((r.key(), verified == Some(r.first))));
    routes
}
