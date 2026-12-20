//! Unit-cost, bounded search. Only the first move and its distance to the
//! goal leave this call. No suffix of a plan becomes a queued operation.
use crate::fx::{FxHashSet, FxHasher};
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};

pub(super) const STATE_LIMIT: usize = 4096;
const STACK_CAP: usize = 128;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Route<'a> {
    pub first: &'a str,
    pub turns: i64,
}

#[inline]
fn hash_slot<S: Hash>(s: &S) -> usize {
    let mut h = FxHasher::default();
    s.hash(&mut h);
    h.finish() as usize
}

#[inline]
fn try_insert_stack<S: Copy + Eq + Hash>(
    seen_slots: &mut [u8; 256],
    seen_buf: &mut [S; STACK_CAP],
    seen_len: &mut usize,
    val: S,
) -> Option<bool> {
    let mut slot = hash_slot(&val) & 255;
    loop {
        let tag = seen_slots[slot];
        if tag == 0 {
            if *seen_len >= STACK_CAP {
                return None;
            }
            let idx = *seen_len;
            seen_buf[idx] = val;
            *seen_len = idx + 1;
            seen_slots[slot] = (idx + 1) as u8;
            return Some(true);
        }
        if seen_buf[usize::from(tag - 1)] == val {
            return Some(false);
        }
        slot = (slot + 1) & 255;
    }
}

pub(super) fn shortest<'a, S, E>(
    start: S,
    time: i64,
    legal: &[String],
    done: impl Fn(S) -> bool,
    edges: impl Fn(S) -> E,
) -> Option<Route<'a>>
where
    S: Copy + Eq + Hash,
    E: IntoIterator<Item = (&'a str, S)>,
{
    if time <= 0 || legal.is_empty() || done(start) {
        return None;
    }
    let initial = edges(start).into_iter();
    let upper = initial.size_hint().1;
    // Small fixed-arity transition models (<= 8 actions) fit on the stack:
    // resolve 1-step wins, dead-ends, and <= 128-state plans with O(1) stack
    // hash lookup and zero heap allocs; pack `(turns << 3) | first_idx` in `u16`.
    let max_turns = time.min(STATE_LIMIT as i64 + 1) as u16;
    if upper.is_some_and(|n| n <= 8) {
        let mut layer1: [Option<(&'a str, S)>; 8] = [None; 8];
        let mut len = 0usize;
        let mut overflow = None;
        for (name, next) in initial {
            if next == start || !legal.iter().any(|a| a == name) {
                continue;
            }
            if layer1[..len]
                .iter()
                .flatten()
                .any(|(_, seen)| *seen == next)
            {
                continue;
            }
            if len < layer1.len() {
                layer1[len] = Some((name, next));
                len += 1;
            } else {
                overflow = Some((name, next));
                break;
            }
        }
        if overflow.is_none() {
            if len == 0 {
                return None;
            }
            if let Some(&(first, _)) = layer1[..len].iter().flatten().find(|(_, s)| done(*s)) {
                return Some(Route { first, turns: 1 });
            }
            if max_turns == 1 {
                return None;
            }
            let mut first_names = [""; 8];
            let mut seen_slots = [0u8; 256];
            let mut seen_buf = [start; STACK_CAP];
            let mut seen_len = 0usize;
            let _ = try_insert_stack(&mut seen_slots, &mut seen_buf, &mut seen_len, start);
            let mut q_buf = [(start, 0u16); STACK_CAP];
            let mut q_head = 0usize;
            let mut q_tail = 0usize;
            let limit_meta = max_turns << 3;
            for (idx, &(first, next)) in layer1[..len].iter().flatten().enumerate() {
                first_names[idx] = first;
                let _ = try_insert_stack(&mut seen_slots, &mut seen_buf, &mut seen_len, next);
                q_buf[q_tail] = (next, (1u16 << 3) | (idx as u16));
                q_tail += 1;
            }
            while q_head < q_tail {
                let (state, meta) = q_buf[q_head];
                q_head += 1;
                if done(state) {
                    return Some(Route {
                        first: first_names[usize::from(meta & 7)],
                        turns: i64::from(meta >> 3),
                    });
                }
                if meta >= limit_meta {
                    continue;
                }
                let next_meta = meta + 8;
                let mut iter = edges(state).into_iter();
                while let Some((_, next)) = iter.next() {
                    match try_insert_stack(&mut seen_slots, &mut seen_buf, &mut seen_len, next) {
                        Some(false) => continue,
                        Some(true) => {
                            q_buf[q_tail] = (next, next_meta);
                            q_tail += 1;
                        }
                        None => {
                            let mut queue = VecDeque::with_capacity(512);
                            let mut seen =
                                FxHashSet::with_capacity_and_hasher(512, Default::default());
                            for &s in &seen_buf[..seen_len] {
                                seen.insert(s);
                            }
                            for &item in &q_buf[q_head..q_tail] {
                                queue.push_back(item);
                            }
                            seen.insert(next);
                            queue.push_back((next, next_meta));
                            for (_, rem_next) in iter {
                                if seen.insert(rem_next) {
                                    if seen.len() > STATE_LIMIT {
                                        return None;
                                    }
                                    queue.push_back((rem_next, next_meta));
                                }
                            }
                            return bfs_compact(
                                &mut queue,
                                &mut seen,
                                &first_names,
                                limit_meta,
                                done,
                                edges,
                            );
                        }
                    }
                }
            }
            return None;
        }
        // Defensive fallback if a custom iterator exceeded its reported size_hint.
        let mut queue = VecDeque::with_capacity(64);
        let mut seen = FxHashSet::with_capacity_and_hasher(64, Default::default());
        seen.insert(start);
        for &(first, next) in layer1[..len].iter().flatten() {
            seen.insert(next);
            queue.push_back((next, 1, first));
        }
        if let Some((first, next)) = overflow {
            if seen.insert(next) {
                queue.push_back((next, 1, first));
            }
        }
        return bfs_loop(&mut queue, &mut seen, time, done, edges);
    }

    // When only one turn remains, a first-layer goal is the whole route.
    // Keep the bounded search for unknown or potentially oversized layers.
    if time == 1 && upper.is_some_and(|n| n < STATE_LIMIT) {
        return initial
            .filter(|(name, next)| *next != start && legal.iter().any(|a| a == name))
            .find(|(_, next)| done(*next))
            .map(|(first, _)| Route { first, turns: 1 });
    }
    let mut queue = VecDeque::new();
    let mut seen = FxHashSet::default();
    for (name, next) in initial {
        if next == start || !legal.iter().any(|a| a == name) {
            continue;
        }
        if seen.is_empty() {
            seen.insert(start);
        }
        if seen.insert(next) {
            if seen.len() > STATE_LIMIT {
                return None;
            }
            queue.push_back((next, 1, name));
        }
    }
    bfs_loop(&mut queue, &mut seen, time, done, edges)
}

fn bfs_compact<'a, S, E>(
    queue: &mut VecDeque<(S, u16)>,
    seen: &mut FxHashSet<S>,
    first_names: &[&'a str; 8],
    limit_meta: u16,
    done: impl Fn(S) -> bool,
    edges: impl Fn(S) -> E,
) -> Option<Route<'a>>
where
    S: Copy + Eq + Hash,
    E: IntoIterator<Item = (&'a str, S)>,
{
    while let Some((state, meta)) = queue.pop_front() {
        if done(state) {
            return Some(Route {
                first: first_names[usize::from(meta & 7)],
                turns: i64::from(meta >> 3),
            });
        }
        if meta >= limit_meta {
            continue;
        }
        let next_meta = meta + 8;
        for (_, next) in edges(state) {
            if seen.insert(next) {
                if seen.len() > STATE_LIMIT {
                    return None;
                }
                queue.push_back((next, next_meta));
            }
        }
    }
    None
}

fn bfs_loop<'a, S, E>(
    queue: &mut VecDeque<(S, i64, &'a str)>,
    seen: &mut FxHashSet<S>,
    time: i64,
    done: impl Fn(S) -> bool,
    edges: impl Fn(S) -> E,
) -> Option<Route<'a>>
where
    S: Copy + Eq + Hash,
    E: IntoIterator<Item = (&'a str, S)>,
{
    while let Some((state, turns, first)) = queue.pop_front() {
        if done(state) {
            return Some(Route { first, turns });
        }
        if turns >= time {
            continue;
        }
        for (_, next) in edges(state) {
            if seen.insert(next) {
                if seen.len() > STATE_LIMIT {
                    return None;
                }
                queue.push_back((next, turns + 1, first));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_turn_keeps_the_first_legal_goal_in_edge_order() {
        let legal = ["B".to_owned(), "C".to_owned()];
        let route = shortest(
            0,
            1,
            &legal,
            |x| x == 2,
            |_| [("A", 2), ("B", 0), ("C", 2), ("B", 2)],
        );
        assert_eq!(
            route,
            Some(Route {
                first: "C",
                turns: 1,
            })
        );
    }

    #[test]
    fn last_turn_still_rejects_an_oversized_first_layer() {
        let legal = ["go".to_owned()];
        let at_limit = shortest(
            0,
            1,
            &legal,
            |x| x == 1,
            |_| (1..STATE_LIMIT).map(|x| ("go", x)),
        );
        assert!(at_limit.is_some());
        let above_limit = shortest(
            0,
            1,
            &legal,
            |x| x == 1,
            |_| (1..=STATE_LIMIT).map(|x| ("go", x)),
        );
        assert_eq!(above_limit, None);
    }
}
