//! Meet in the middle only if every ordering that reaches the goal is valid.
//! No solution suffix, witness sequence or proposal survives this call.
use super::model::{Action, Band, Effect, InlineVec, Readings, MAX_ACTIONS, WIDTH};
use super::search::{Route, STATE_LIMIT};

type Move<'a> = (&'a str, Readings);

// To cross an inclusive edge one must travel *more* than the initial
// distance to it. Getting back to the nearest target endpoint also costs
// at least one unit beyond its distance to that edge. Even the fastest
// outward and inward moves need separate turns. Zero speed forbids a leg.
fn could_return(start_gap: i64, goal_gap: i64, out: i64, back: i64, time: i64) -> bool {
    out > 0 && back > 0 && start_gap / out + 1 + goal_gap / back + 1 <= time
}

#[cfg(test)]
pub(super) fn commuting<'a>(
    start: Readings,
    target: [Band; WIDTH],
    actions: &[&Action<'a>],
    time: i64,
) -> Option<InlineVec<Move<'a>, MAX_ACTIONS>> {
    let mut slots = [None; MAX_ACTIONS];
    if !(5..=MAX_ACTIONS).contains(&actions.len()) {
        return None;
    }
    for (dst, &a) in slots.iter_mut().zip(actions) {
        *dst = Some(a);
    }
    commuting_opt(start, target, &slots[..actions.len()], time)
}

pub(super) fn commuting_opt<'a>(
    start: Readings,
    target: [Band; WIDTH],
    actions: &[Option<&Action<'a>>],
    time: i64,
) -> Option<InlineVec<Move<'a>, MAX_ACTIONS>> {
    // At most C(8+6,6)=3003 multisets in six turns, or C(4+12,4)=1820
    // with four buttons. The ordinary BFS already fits in either case.
    if !(7..=12).contains(&time) || !(5..=MAX_ACTIONS).contains(&actions.len()) {
        return None;
    }
    let mut moves: InlineVec<Move<'a>, MAX_ACTIONS> = InlineVec::default();
    let mut up = [0; WIDTH];
    let mut down = [0; WIDTH];
    for slot in actions {
        let action = (*slot)?;
        let Effect::Add(delta) = action.effect else {
            return None;
        };
        if !action.requires.is_empty() {
            return None;
        }
        for i in 0..WIDTH {
            up[i] = up[i].max(delta[i]);
            down[i] = down[i].max(-delta[i]);
        }
        moves.push((action.name, delta));
    }
    // Out-of-range partial sums are harmless only when they cannot occur
    // in any completion. Otherwise keep ordered BFS and check each press.
    for i in 0..WIDTH {
        if could_return(start[i], target[i].lo, down[i], up[i], time)
            || could_return(999 - start[i], 999 - target[i].hi, up[i], down[i], time)
        {
            return None;
        }
    }
    Some(moves)
}

// Each move delta is in -999..=999 and `depth <= 6`, so partial sums are
// strictly within -5994..=5994 (`i16`). Compact 12-byte `Half` and 8-byte
// contiguous `Suffix` fit the entire meet-in-the-middle table in L1/L2 cache.
#[derive(Clone, Copy, Default)]
struct Half {
    delta: [i16; WIDTH],
    first: u8,
    last: u8,
    turns: u8,
}

#[derive(Clone, Copy, Default)]
struct Suffix([i16; WIDTH]);

#[inline]
fn gcd(mut a: i64, mut b: i64) -> i64 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

fn multiset_bound(k: usize, depth: usize) -> usize {
    // C(k + depth, depth) for total multisets of length 0..=depth.
    let mut num = 1usize;
    for step in 1..=depth {
        num = num.saturating_mul(k + step) / step;
    }
    num.min(STATE_LIMIT)
}

pub(super) fn shortest<'a>(
    start: Readings,
    target: [Band; WIDTH],
    moves: &[Move<'a>],
    time: i64,
) -> Option<Route<'a>> {
    let fits =
        |d: [i16; WIDTH]| (0..WIDTH).all(|i| target[i].distance(start[i] + i64::from(d[i])) == 0);
    if fits([0; WIDTH]) || moves.is_empty() || time <= 0 {
        return None;
    }
    let mut up = [0i64; WIDTH];
    let mut down = [0i64; WIDTH];
    let mut max_l1 = 0i64;
    for &(_, d) in moves {
        let mut l1 = 0i64;
        for i in 0..WIDTH {
            up[i] = up[i].max(d[i]);
            down[i] = down[i].max(-d[i]);
            l1 += d[i].abs();
        }
        max_l1 = max_l1.max(l1);
    }
    let start_l1: i64 = (0..WIDTH).map(|i| target[i].distance(start[i])).sum();
    if start_l1 > time * max_l1 {
        return None;
    }
    for i in 0..WIDTH {
        if start[i] + time * up[i] < target[i].lo || start[i] - time * down[i] > target[i].hi {
            return None;
        }
        let g = moves.iter().fold(0i64, |acc, &(_, d)| gcd(acc, d[i].abs()));
        if g == 0 {
            if target[i].distance(start[i]) != 0 {
                return None;
            }
        } else if g > 1 {
            let rem_mod = (start[i] - target[i].lo).rem_euclid(g);
            if target[i].lo + rem_mod > target[i].hi {
                return None;
            }
        }
    }

    let depth = (time + 1) / 2;
    let move_deltas: [[i16; WIDTH]; MAX_ACTIONS] =
        std::array::from_fn(|idx| moves.get(idx).map_or([0; WIDTH], |m| m.1.map(|v| v as i16)));

    const STACK_HALVES: usize = 256;
    let mut stack_halves = [Half::default(); STACK_HALVES];
    let mut stack_len = 1usize;
    let mut heap_halves: Option<Vec<Half>> = None;
    let mut layer = 0usize;

    for turns in 1..=depth as u8 {
        let rem = time - i64::from(turns);
        let max_rem_l1 = rem * max_l1;
        let end = heap_halves.as_ref().map_or(stack_len, Vec::len);
        for index in layer..end {
            let prev = match &heap_halves {
                Some(v) => v[index],
                None => stack_halves[index],
            };
            // Nondecreasing declaration indices enumerate each multiset once,
            // in the same first-button order as breadth-first search.
            for last in usize::from(prev.last)..moves.len() {
                let first = if turns == 1 { last as u8 } else { prev.first };
                let md = move_deltas[last];
                let delta = std::array::from_fn(|i| prev.delta[i] + md[i]);
                let mut l1_gap = 0i64;
                let mut reachable = true;
                for i in 0..WIDTH {
                    let v = start[i] + i64::from(delta[i]);
                    if v + rem * up[i] < target[i].lo || v - rem * down[i] > target[i].hi {
                        reachable = false;
                        break;
                    }
                    l1_gap += target[i].distance(v);
                }
                if !reachable || l1_gap > max_rem_l1 {
                    continue;
                }
                if l1_gap == 0 {
                    return Some(Route {
                        first: moves[usize::from(first)].0,
                        turns: i64::from(turns),
                    });
                }
                let current_len = heap_halves.as_ref().map_or(stack_len, Vec::len);
                if current_len == STATE_LIMIT {
                    return None;
                }
                let half = Half {
                    delta,
                    first,
                    last: last as u8,
                    turns,
                };
                if let Some(v) = &mut heap_halves {
                    v.push(half);
                } else if stack_len < STACK_HALVES {
                    stack_halves[stack_len] = half;
                    stack_len += 1;
                } else {
                    let mut v = Vec::with_capacity(multiset_bound(moves.len(), depth as usize));
                    v.extend_from_slice(&stack_halves[..stack_len]);
                    v.push(half);
                    heap_halves = Some(v);
                }
            }
        }
        layer = end;
    }

    // For T > depth every solution splits into T-depth and depth actions.
    // Search shorter prefixes first; sort only the suffixes. On an even
    // horizon the final layer must also serve as prefixes in declaration order.
    let halves: &[Half] = match &heap_halves {
        Some(v) => v.as_slice(),
        None => &stack_halves[..stack_len],
    };
    let suffix_slice = &halves[layer..];
    if suffix_slice.is_empty() {
        return None;
    }
    let axis = (0..WIDTH).max_by_key(|&i| {
        let (lo, hi) = moves
            .iter()
            .fold((0, 0), |(lo, hi), (_, d)| (lo.min(d[i]), hi.max(d[i])));
        (hi - lo) * depth / (target[i].hi - target[i].lo + 1)
    })?;
    let mut min_s = [i16::MAX; WIDTH];
    let mut max_s = [i16::MIN; WIDTH];
    let mut stack_suffixes = [Suffix::default(); STACK_HALVES];
    let mut heap_suffixes: Option<Vec<Suffix>> = if suffix_slice.len() > STACK_HALVES {
        Some(Vec::with_capacity(suffix_slice.len()))
    } else {
        None
    };
    for (idx, h) in suffix_slice.iter().enumerate() {
        for i in 0..WIDTH {
            min_s[i] = min_s[i].min(h.delta[i]);
            max_s[i] = max_s[i].max(h.delta[i]);
        }
        if let Some(v) = &mut heap_suffixes {
            v.push(Suffix(h.delta));
        } else {
            stack_suffixes[idx] = Suffix(h.delta);
        }
    }
    let suffixes: &mut [Suffix] = match &mut heap_suffixes {
        Some(v) => v.as_mut_slice(),
        None => &mut stack_suffixes[..suffix_slice.len()],
    };
    suffixes.sort_unstable_by_key(|s| s.0[axis]);
    for prefix in halves
        .iter()
        .skip(1)
        .take_while(|p| i64::from(p.turns) + depth <= time)
    {
        if (0..WIDTH).any(|i| {
            let b = start[i] + i64::from(prefix.delta[i]);
            b + i64::from(max_s[i]) < target[i].lo || b + i64::from(min_s[i]) > target[i].hi
        }) {
            continue;
        }
        let base = start[axis] + i64::from(prefix.delta[axis]);
        let from = suffixes.partition_point(|s| base + i64::from(s.0[axis]) < target[axis].lo);
        for suffix in &suffixes[from..] {
            if base + i64::from(suffix.0[axis]) > target[axis].hi {
                break;
            }
            if fits(std::array::from_fn(|i| prefix.delta[i] + suffix.0[i])) {
                return Some(Route {
                    first: moves[usize::from(prefix.first)].0,
                    turns: i64::from(prefix.turns) + depth,
                });
            }
        }
    }
    None
}
