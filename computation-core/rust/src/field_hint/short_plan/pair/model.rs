//! Fixed-size public readings, shared by classic pairs and declared panels.
//! Unused coordinates have value, target and change zero.
use super::{search, Goal, Residual};
use std::{
    fmt::Write,
    ops::{Deref, DerefMut},
};

pub(super) const WIDTH: usize = 4;
pub(super) const MAX_ACTIONS: usize = 8;
// One bit per ordered event / window in the local prediction context.
pub(super) const MAX_RULES: usize = u8::BITS as usize;
pub(super) type Readings = [i64; WIDTH];

/// Zero-heap-allocation fixed-capacity array for small Copy rule vectors.
#[derive(Clone, Copy)]
pub(super) struct InlineVec<T: Copy, const CAP: usize> {
    items: [T; CAP],
    len: u8,
}

impl<T: Copy + Default, const CAP: usize> Default for InlineVec<T, CAP> {
    fn default() -> Self {
        Self {
            items: [T::default(); CAP],
            len: 0,
        }
    }
}

impl<T: Copy, const CAP: usize> InlineVec<T, CAP> {
    pub fn push(&mut self, item: T) {
        let idx = usize::from(self.len);
        assert!(idx < CAP, "InlineVec capacity exceeded");
        self.items[idx] = item;
        self.len += 1;
    }

    #[cfg(test)]
    pub fn clear(&mut self) {
        self.len = 0;
    }
}

impl<T: Copy, const CAP: usize> Deref for InlineVec<T, CAP> {
    type Target = [T];

    #[inline]
    fn deref(&self) -> &[T] {
        &self.items[..usize::from(self.len)]
    }
}

impl<T: Copy, const CAP: usize> DerefMut for InlineVec<T, CAP> {
    #[inline]
    fn deref_mut(&mut self) -> &mut [T] {
        let len = usize::from(self.len);
        &mut self.items[..len]
    }
}

impl<'a, T: Copy, const CAP: usize> IntoIterator for &'a InlineVec<T, CAP> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<T: Copy + PartialEq, const CAP: usize> PartialEq for InlineVec<T, CAP> {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl<T: Copy + Eq, const CAP: usize> Eq for InlineVec<T, CAP> {}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Band {
    pub lo: i64,
    pub hi: i64,
}

impl Band {
    pub fn exact(n: i64) -> Self {
        Self { lo: n, hi: n }
    }

    #[inline]
    pub fn distance(self, n: i64) -> i64 {
        (n - n.clamp(self.lo, self.hi)).abs()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TermOp {
    Add(i16),
    Set(i16),
    Mul(i16),
}

impl Default for TermOp {
    fn default() -> Self {
        Self::Add(0)
    }
}

#[derive(Clone, Copy)]
pub(super) enum Effect {
    Flip(i64, i64),
    Add(Readings),
    Ops([TermOp; WIDTH]),
}

impl Default for Effect {
    fn default() -> Self {
        Self::Add([0; WIDTH])
    }
}

impl Effect {
    #[inline]
    pub(super) fn apply(&self, mut values: Readings) -> Option<Readings> {
        match self {
            Self::Flip(a, b) => {
                values[0] ^= a;
                values[1] ^= b;
            }
            Self::Add(delta) => {
                for (v, d) in values.iter_mut().zip(delta) {
                    *v = v.checked_add(*d).filter(|n| (0..=999).contains(n))?;
                }
            }
            Self::Ops(ops) => {
                for (v, op) in values.iter_mut().zip(ops) {
                    *v = match *op {
                        TermOp::Add(d) => v
                            .checked_add(i64::from(d))
                            .filter(|n| (0..=999).contains(n))?,
                        TermOp::Set(n) => i64::from(n),
                        TermOp::Mul(k) => v
                            .checked_mul(i64::from(k))
                            .filter(|n| (0..=999).contains(n))?,
                    };
                }
            }
        }
        Some(values)
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Check {
    pub index: usize,
    pub limit: Band,
}

impl Check {
    #[inline]
    fn matches(&self, values: &Readings) -> bool {
        self.limit.distance(values[self.index]) == 0
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Window {
    pub start_turn: u64,
    pub end_turn: u64,
    pub check: Check,
}

impl Window {
    #[inline]
    pub fn contains_turn(&self, turn: u64) -> bool {
        self.start_turn <= turn && turn <= self.end_turn
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Action<'a> {
    pub name: &'a str,
    pub requires: InlineVec<Check, WIDTH>,
    pub effect: Effect,
}

impl Action<'_> {
    #[inline]
    pub fn available(&self, values: &Readings) -> bool {
        self.requires.iter().all(|c| c.matches(values))
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Event {
    pub when: InlineVec<Check, WIDTH>,
    pub effect: Effect,
}

pub(super) struct Model<'a> {
    pub start: Readings,
    pub target: [Band; WIDTH],
    pub goal: Goal,
    pub keys: InlineVec<&'a str, WIDTH>,
    pub actions: InlineVec<Action<'a>, MAX_ACTIONS>,
    pub events: InlineVec<Event, MAX_RULES>,
    pub turn: u64,
    pub windows: InlineVec<Window, MAX_RULES>,
    pub unlocks: InlineVec<&'a str, MAX_ACTIONS>,
}

#[inline]
fn axis_delta(effect: &Effect, axis: usize) -> Option<i64> {
    match effect {
        Effect::Add(d) => Some(d[axis]),
        Effect::Ops(ops) => match ops[axis] {
            TermOp::Add(d) => Some(i64::from(d)),
            TermOp::Set(_) | TermOp::Mul(_) => None,
        },
        Effect::Flip(a, b) => match axis {
            0 => (*a == 0).then_some(0),
            1 => (*b == 0).then_some(0),
            _ => Some(0),
        },
    }
}

#[inline]
fn pack_state_1(r: Readings, tick: u16) -> u64 {
    (r[0] as u64)
        | ((r[1] as u64) << 13)
        | ((r[2] as u64) << 26)
        | ((r[3] as u64) << 39)
        | (u64::from(tick) << 52)
}

#[inline]
fn unpack_state_1(p: u64) -> (Readings, u16) {
    (
        [
            (p & 0x1fff) as i64,
            ((p >> 13) & 0x1fff) as i64,
            ((p >> 26) & 0x1fff) as i64,
            ((p >> 39) & 0x1fff) as i64,
        ],
        (p >> 52) as u16,
    )
}

impl<'a> Model<'a> {
    pub fn pair(
        start: (i64, i64),
        target: (i64, i64),
        goal: Goal,
        edges: impl IntoIterator<Item = (&'a str, Effect)>,
    ) -> Self {
        let mut actions = InlineVec::default();
        for (name, effect) in edges {
            actions.push(Action {
                name,
                effect,
                requires: InlineVec::default(),
            });
        }
        Self {
            start: [start.0, start.1, 0, 0],
            target: [target.0, target.1, 0, 0].map(Band::exact),
            goal,
            keys: InlineVec::default(),
            actions,
            events: InlineVec::default(),
            turn: 0,
            windows: InlineVec::default(),
            unlocks: InlineVec::default(),
        }
    }

    pub fn gap(&self) -> i64 {
        // A transfer closes the same gap in both stores.
        if self.goal == Goal::Balance {
            return self.target[0].distance(self.start[0]);
        }
        self.target
            .iter()
            .zip(self.start)
            .map(|(b, n)| b.distance(n))
            .sum()
    }

    #[inline]
    pub fn allowed(&self, turn: u64, values: &Readings) -> bool {
        self.windows
            .iter()
            .all(|w| !w.contains_turn(turn) || w.check.matches(values))
    }

    #[inline]
    pub fn window_mask(&self, turn: u64) -> u8 {
        self.windows.iter().enumerate().fold(0, |mask, (i, w)| {
            mask | (u8::from(w.contains_turn(turn)) << i)
        })
    }

    #[inline]
    pub(super) fn finished(&self, values: &Readings) -> bool {
        self.target
            .iter()
            .zip(values)
            .all(|(b, n)| b.distance(*n) == 0)
    }

    // Conditions narrow the live menu, never introduce a new button. Like
    // world.play, later events see earlier changes; never iterate to a fixpoint.
    #[inline]
    pub fn settle(&self, action: &Action, values: Readings) -> Option<(Readings, u8)> {
        if !action.available(&values) {
            return None;
        }
        let mut next = action.effect.apply(values)?;
        let mut fired = 0;
        for (index, event) in self.events.iter().enumerate() {
            if event.when.iter().all(|c| c.matches(&next)) {
                next = event.effect.apply(next)?;
                fired |= 1 << index;
            }
        }
        Some((next, fired))
    }

    pub fn counts_for_stall(&self, button: &str) -> bool {
        self.actions.iter().any(|a| {
            a.name == button
                && ((self.windows.is_empty()
                    && self.events.is_empty()
                    && !matches!(a.effect, Effect::Ops(_)))
                    || self
                        .settle(a, self.start)
                        .is_some_and(|(next, _)| next != self.start))
        })
    }

    pub fn conditional(&self) -> bool {
        !self.events.is_empty()
            || self
                .actions
                .iter()
                .any(|a| !a.requires.is_empty() || matches!(a.effect, Effect::Ops(_)))
    }

    // Only the first step is shown. Do not retain predictions as observations.
    pub fn forecast(&self, first: &str) -> Option<String> {
        let action = self.actions.iter().find(|a| a.name == first)?;
        let (values, fired) = self.settle(action, self.start)?;
        let mut out = String::with_capacity(96);
        out.push_str("按题面推算，本拍");
        if !self.events.is_empty() {
            let _ = write!(out, "触发 {} 项事件，", fired.count_ones());
        }
        out.push_str("结束时");
        for (i, (k, n)) in self.keys.iter().zip(values).enumerate() {
            if i > 0 {
                out.push('，');
            }
            let _ = write!(out, "{k}={n}");
        }
        out.push_str("。以实际结算为准。");
        Some(out)
    }

    pub fn route(
        &self,
        legal: &[String],
        excluded: &[&str],
        time: i64,
    ) -> Option<search::Route<'a>> {
        self.paths_from((self.start, self.turn), legal, excluded, time, [None], true)
    }

    // Each scenario follows the same buttons until it wins. Keeping both
    // readings in the visited key prevents merging different future risks.
    pub fn paths<const N: usize>(
        &self,
        legal: &[String],
        excluded: &[&str],
        time: i64,
        scenarios: [Option<(&str, Residual)>; N],
    ) -> Option<search::Route<'a>> {
        self.paths_from(
            (self.start, self.turn),
            legal,
            excluded,
            time,
            scenarios,
            false,
        )
    }

    pub(super) fn paths_from<const N: usize>(
        &self,
        (start, turn): (Readings, u64),
        legal: &[String],
        excluded: &[&str],
        time: i64,
        scenarios: [Option<(&str, Residual)>; N],
        allow_declared_unlocks: bool,
    ) -> Option<search::Route<'a>> {
        let mut action_buf: [Option<&Action<'a>>; MAX_ACTIONS] = [None; MAX_ACTIONS];
        let mut action_len = 0usize;
        for a in &self.actions {
            if !excluded.contains(&a.name)
                && (legal.iter().any(|s| s == a.name)
                    // A prerequisite alone does not guarantee the UI will expose a
                    // missing button. Require a public unlock declaration as well.
                    || (allow_declared_unlocks
                        && self.unlocks.contains(&a.name)
                        && !a.available(&start)))
            {
                action_buf[action_len] = Some(a);
                action_len += 1;
            }
        }
        let actions = &action_buf[..action_len];
        if N == 1 && scenarios[0].is_none() && self.events.is_empty() && self.windows.is_empty() {
            if let Some(moves) = super::additive::commuting_opt(start, self.target, actions, time) {
                return super::additive::shortest(start, self.target, &moves, time);
            }
        }
        if scenarios.iter().any(Option::is_none) && !self.can_reach_within(start, actions, time) {
            return None;
        }
        // Identical readings at different times can admit different moves.
        // Once the last window has closed, merge them as in a static puzzle.
        let end = self.windows.iter().map(|w| w.end_turn).max().unwrap_or(0);
        // `end <= 999`, so active ticks fit in `1..=999` (`0` = `None`).
        let next_tick = |t: u64| if t < end { (t + 1) as u16 } else { 0 };
        if N == 1 {
            let scenario = scenarios[0];
            if scenario.is_none() && end == 0 {
                if self.events.is_empty() {
                    return search::shortest(
                        pack_state_1(start, 0),
                        time,
                        legal,
                        |packed| self.finished(&unpack_state_1(packed).0),
                        |packed| {
                            let (values, _) = unpack_state_1(packed);
                            actions.iter().filter_map(move |slot| {
                                let action = (*slot)?;
                                if !action.available(&values) {
                                    return None;
                                }
                                let settled = action.effect.apply(values)?;
                                Some((action.name, pack_state_1(settled, 0)))
                            })
                        },
                    );
                }
                return search::shortest(
                    pack_state_1(start, 0),
                    time,
                    legal,
                    |packed| self.finished(&unpack_state_1(packed).0),
                    |packed| {
                        let (values, _) = unpack_state_1(packed);
                        actions.iter().filter_map(move |slot| {
                            let action = (*slot)?;
                            let (settled, _) = self.settle(action, values)?;
                            Some((action.name, pack_state_1(settled, 0)))
                        })
                    },
                );
            }
            return search::shortest(
                pack_state_1(start, next_tick(turn)),
                time,
                legal,
                |packed| self.finished(&unpack_state_1(packed).0),
                |packed| {
                    let (values, tick_u16) = unpack_state_1(packed);
                    let tick = (tick_u16 != 0).then_some(u64::from(tick_u16));
                    actions.iter().filter_map(move |slot| {
                        let action = (*slot)?;
                        let (mut settled, events) = self.settle(action, values)?;
                        if let Some((button, residual)) = scenario {
                            if action.name == button {
                                let windows = tick.map_or(0, |t| self.window_mask(t));
                                settled = residual.project(settled, events, windows)?;
                            }
                        }
                        if tick.is_some_and(|t| !self.allowed(t, &settled)) {
                            return None;
                        }
                        Some((
                            action.name,
                            pack_state_1(settled, tick.map_or(0, next_tick)),
                        ))
                    })
                },
            );
        }
        if N == 2 {
            let s0 = scenarios[0];
            let s1 = scenarios[1];
            let init = u128::from(pack_state_1(start, next_tick(turn)))
                | (u128::from(pack_state_1(start, 0)) << 64);
            return search::shortest(
                init,
                time,
                legal,
                |packed| {
                    self.finished(&unpack_state_1(packed as u64).0)
                        && self.finished(&unpack_state_1((packed >> 64) as u64).0)
                },
                |packed| {
                    let (v0, tick_u16) = unpack_state_1(packed as u64);
                    let (v1, _) = unpack_state_1((packed >> 64) as u64);
                    let tick = (tick_u16 != 0).then_some(u64::from(tick_u16));
                    actions.iter().filter_map(move |slot| {
                        let action = (*slot)?;
                        let step_one = |values: Readings, sc: Option<(&str, Residual)>| {
                            if self.finished(&values) {
                                return Some(values);
                            }
                            let (mut settled, events) = self.settle(action, values)?;
                            if let Some((button, residual)) = sc {
                                if action.name == button {
                                    let windows = tick.map_or(0, |t| self.window_mask(t));
                                    settled = residual.project(settled, events, windows)?;
                                }
                            }
                            if tick.is_some_and(|t| !self.allowed(t, &settled)) {
                                return None;
                            }
                            Some(settled)
                        };
                        let n0 = step_one(v0, s0)?;
                        let n1 = step_one(v1, s1)?;
                        let nt = tick.map_or(0, next_tick);
                        let out = u128::from(pack_state_1(n0, nt))
                            | (u128::from(pack_state_1(n1, 0)) << 64);
                        Some((action.name, out))
                    })
                },
            );
        }
        let packed_start = [pack_state_1(start, 0); N];
        search::shortest(
            (packed_start, next_tick(turn)),
            time,
            legal,
            |(states, _)| states.iter().all(|&p| self.finished(&unpack_state_1(p).0)),
            |(states, tick_u16)| {
                let tick = (tick_u16 != 0).then_some(u64::from(tick_u16));
                actions.iter().filter_map(move |slot| {
                    let action = (*slot)?;
                    let mut next = states;
                    for (packed_val, scenario) in next.iter_mut().zip(scenarios) {
                        let values = unpack_state_1(*packed_val).0;
                        if N > 1 && self.finished(&values) {
                            continue;
                        }
                        let (mut settled, events) = self.settle(action, values)?;
                        if let Some((button, residual)) = scenario {
                            if action.name == button {
                                let windows = tick.map_or(0, |t| self.window_mask(t));
                                settled = residual.project(settled, events, windows)?;
                            }
                        }
                        if tick.is_some_and(|t| !self.allowed(t, &settled)) {
                            return None;
                        }
                        *packed_val = pack_state_1(settled, 0);
                    }
                    Some((action.name, (next, tick.map_or(0, next_tick))))
                })
            },
        )
    }

    /// Necessary root-level mathematical reachability envelope over `1..=time`
    /// turns on additive coordinates. Never alters `STATE_LIMIT` behavior on
    /// solvable instances because it runs once before `search::shortest`.
    fn can_reach_within(
        &self,
        start: Readings,
        actions: &[Option<&Action<'_>>],
        time: i64,
    ) -> bool {
        if time <= 0 || actions.is_empty() || self.finished(&start) {
            return false;
        }
        let mut add_axis = [false; WIDTH];
        let mut act_deltas = [[0i64; WIDTH]; MAX_ACTIONS];
        let act_len = actions.len();
        let mut any_add = false;
        for i in 0..WIDTH {
            let mut ok = true;
            let mut max_act = i64::MIN;
            let mut min_act = i64::MAX;
            for (a_idx, slot) in actions.iter().enumerate() {
                let Some(act) = *slot else { continue };
                if let Some(d) = axis_delta(&act.effect, i) {
                    act_deltas[a_idx][i] = d;
                    max_act = max_act.max(d);
                    min_act = min_act.min(d);
                } else {
                    ok = false;
                    break;
                }
            }
            if !ok || max_act == i64::MIN {
                continue;
            }
            let mut ev_up = 0i64;
            let mut ev_down = 0i64;
            for ev in &self.events {
                if let Some(d) = axis_delta(&ev.effect, i) {
                    if d > 0 {
                        ev_up += d;
                    } else if d < 0 {
                        ev_down += d;
                    }
                } else {
                    ok = false;
                    break;
                }
            }
            if !ok {
                continue;
            }
            add_axis[i] = true;
            any_add = true;
            let u = max_act + ev_up;
            let max_reach = if u >= 0 {
                start[i].saturating_add(time.saturating_mul(u))
            } else {
                start[i].saturating_add(u)
            };
            if max_reach < self.target[i].lo {
                return false;
            }
            let d = min_act + ev_down;
            let min_reach = if d <= 0 {
                start[i].saturating_add(time.saturating_mul(d))
            } else {
                start[i].saturating_add(d)
            };
            if min_reach > self.target[i].hi {
                return false;
            }
        }
        if any_add {
            let mut dist_sum = 0i64;
            let mut ev_l1 = 0i64;
            for i in 0..WIDTH {
                if add_axis[i] {
                    dist_sum += self.target[i].distance(start[i]);
                    for ev in &self.events {
                        ev_l1 += axis_delta(&ev.effect, i).unwrap_or(0).abs();
                    }
                }
            }
            let mut max_act_l1 = 0i64;
            for row in &act_deltas[..act_len] {
                let mut s = 0i64;
                for i in 0..WIDTH {
                    if add_axis[i] {
                        s += row[i].abs();
                    }
                }
                max_act_l1 = max_act_l1.max(s);
            }
            if dist_sum > time.saturating_mul(max_act_l1.saturating_add(ev_l1)) {
                return false;
            }
        }
        true
    }
}
