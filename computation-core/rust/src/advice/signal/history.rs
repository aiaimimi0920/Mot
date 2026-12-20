//! Short-lived evidence about *whole turns*. The local button is public;
//! the intermediate state between its action and the environment is not.
use crate::{
    advice::Decision,
    context::{DecisionBoard, Frame, Status},
    field_hint::{
        declared_pair, pair_observation, stage_plan, Checkpoint, Estimate, Forecast, Gap,
        PanelProjection, Residual,
    },
    short_str::ShortStr,
};
use serde_json::Value;
use std::{
    collections::VecDeque,
    fmt::Write,
    ops::{Deref, DerefMut},
    sync::Arc,
};
mod estimates;
mod progress;
mod residuals;
pub(crate) use progress::DETOUR;

const WINDOW: usize = 8;
const INLINE_PAIRS: usize = 6;

#[derive(Clone)]
enum SmallPairs<V: Copy> {
    Inline([(ShortStr, V); INLINE_PAIRS], u8),
    Heap(Vec<(ShortStr, V)>),
}

impl<V: Copy + Default> SmallPairs<V> {
    #[inline]
    fn with_capacity(cap: usize) -> Self {
        if cap <= INLINE_PAIRS {
            Self::Inline([(ShortStr::default(), V::default()); INLINE_PAIRS], 0)
        } else {
            Self::Heap(Vec::with_capacity(cap))
        }
    }

    #[inline]
    fn new() -> Self {
        Self::Inline([(ShortStr::default(), V::default()); INLINE_PAIRS], 0)
    }

    #[inline]
    fn push(&mut self, item: (ShortStr, V)) {
        match self {
            Self::Inline(buf, len) => {
                let n = usize::from(*len);
                if n < INLINE_PAIRS {
                    buf[n] = item;
                    *len += 1;
                } else {
                    let mut v = Vec::with_capacity(INLINE_PAIRS * 2);
                    v.extend_from_slice(&buf[..n]);
                    v.push(item);
                    *self = Self::Heap(v);
                }
            }
            Self::Heap(v) => v.push(item),
        }
    }
}

impl<V: Copy> Deref for SmallPairs<V> {
    type Target = [(ShortStr, V)];
    #[inline]
    fn deref(&self) -> &Self::Target {
        match self {
            Self::Inline(buf, len) => &buf[..usize::from(*len)],
            Self::Heap(v) => v.as_slice(),
        }
    }
}

impl<V: Copy> DerefMut for SmallPairs<V> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        match self {
            Self::Inline(buf, len) => &mut buf[..usize::from(*len)],
            Self::Heap(v) => v.as_mut_slice(),
        }
    }
}

impl<V: Copy + PartialEq> PartialEq for SmallPairs<V> {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.deref() == other.deref()
    }
}

impl<V: Copy + Eq> Eq for SmallPairs<V> {}

#[derive(Clone)]
struct Reading {
    frame: Frame,
    scene: ShortStr,
    trial: Arc<Value>,
    remaining: u64,
    button: Option<ShortStr>,
    gauges: SmallPairs<i64>,
    gap: Option<Gap>,
    panel: Option<PanelProjection>,
    checkpoint: Option<Checkpoint>,
    estimate: Option<Estimate>,
}

impl PartialEq for Reading {
    fn eq(&self, other: &Self) -> bool {
        self.frame == other.frame
            && self.scene == other.scene
            && (Arc::ptr_eq(&self.trial, &other.trial) || self.objective() == other.objective())
            && self.remaining == other.remaining
            && self.button == other.button
            && self.gauges == other.gauges
            && self.gap == other.gap
            && self.panel == other.panel
            && self.checkpoint == other.checkpoint
            && self.estimate == other.estimate
    }
}

impl Eq for Reading {}

// Bound both the private window and the plain-text labels echoed to the player.
fn label(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= 24 && s.chars().all(char::is_alphanumeric)
}

impl Reading {
    #[inline]
    fn objective(&self) -> &str {
        self.trial["objective"].as_str().unwrap_or("")
    }

    fn read(board: &DecisionBoard) -> Option<Self> {
        let step = board.player_step.as_ref()?;
        let scene = step.scene;
        let button = match &step.choice {
            Some(c) => Some(ShortStr::try_new(c)?),
            None => None,
        };
        let f = &board.frame;
        let trial_arc = board.trial_arc()?;
        let t = trial_arc.as_ref();
        let state = t["state"].as_object()?;
        let objective = t["objective"].as_str()?;
        let remaining = t["remaining"].as_u64()?;
        if f.status != Status::Playing
            || f.legal.is_empty()
            || remaining == 0
            || objective.trim().is_empty()
            || board.reserve.is_invalid()
            || !board.phase.is_absent()
            || !board.calibration.is_absent()
            || !board.exposure.is_absent()
            || !board.compass.is_absent()
            // Lamp codes (including the unread sentinel) are not quantities.
            // The phase decision reports the current code, never a gain/loss.
            || crate::advice::phase::lamp(objective)
            || !(1..=32).contains(&state.len())
        {
            return None;
        }
        // A recognized but unverifiable stage is a boundary, not a generic
        // sample (e.g. processing another item before the named batch).
        let (gap, panel) = match pair_observation(t, step.choice.as_deref(), &f.legal) {
            Some((gap, panel)) => (Some(gap), panel),
            None => (None, None),
        };
        let checkpoint = if declared_pair(objective) {
            // Button and gauge labels are data, not stage instructions.
            if gap.is_none() || board.has_preview() {
                return None;
            }
            None
        } else {
            match stage_plan(t, objective) {
                Some(_) if board.has_preview() => return None,
                Some(plan) => Some(plan.at?),
                None => None,
            }
        };
        let mut gauges = SmallPairs::with_capacity(state.len());
        for (k, v) in state {
            if !label(k) {
                return None;
            }
            gauges.push((ShortStr::try_new(k)?, v.as_i64()?));
        }
        gauges.sort_unstable();
        Some(Self {
            frame: f.clone(),
            scene,
            trial: Arc::clone(trial_arc),
            remaining,
            button,
            gap,
            panel,
            checkpoint,
            estimate: if board.has_preview() {
                None
            } else {
                Estimate::read(t)
            },
            gauges,
        })
    }

    fn matches_settled(&self, board: &DecisionBoard) -> bool {
        let Some(step) = board.player_step.as_ref() else {
            return false;
        };
        let Some(t) = board.trial() else {
            return false;
        };
        let Some(state) = t["state"].as_object() else {
            return false;
        };
        let f = &board.frame;
        !board.has_preview()
            && !board.reserve.is_invalid()
            && board.phase.is_absent()
            && board.calibration.is_absent()
            && board.exposure.is_absent()
            && board.compass.is_absent()
            && f.status == Status::Playing
            && !f.legal.is_empty()
            && f.epoch == self.frame.epoch
            && f.turn == self.frame.turn
            && f.rev >= self.frame.rev
            && f.reason == self.frame.reason
            && f.legal == self.frame.legal
            && self.scene == step.scene
            && self.button.as_deref() == step.choice.as_deref()
            && t["remaining"].as_u64() == Some(self.remaining)
            && t["objective"].as_str() == Some(self.objective())
            && state.len() == self.gauges.len()
            && self
                .gauges
                .iter()
                .all(|(k, v)| state.get(k.as_str()).and_then(serde_json::Value::as_i64) == Some(*v))
    }

    fn after(&self, before: &Self) -> Option<Sample> {
        let choice = self.button?;
        let choice_str = choice.as_str();
        if !label(choice_str)
            || !before.frame.legal.iter().any(|s| s == choice_str)
            || self.scene != before.scene
            || (!Arc::ptr_eq(&self.trial, &before.trial) && self.objective() != before.objective())
            || self.frame.epoch != before.frame.epoch
            || self.frame.rev <= before.frame.rev
            || before.frame.turn.checked_add(1) != Some(self.frame.turn)
            || before.remaining.checked_sub(1) != Some(self.remaining)
            || self.gauges.len() != before.gauges.len()
        {
            return None;
        }
        let mut net = SmallPairs::new();
        for ((key, now), (old_key, old)) in self.gauges.iter().zip(before.gauges.iter()) {
            if key != old_key {
                return None;
            }
            if now != old {
                net.push((*key, i128::from(*now) - i128::from(*old)));
            }
        }
        let same_menu = self.frame.legal == before.frame.legal;
        let residual = match (&before.panel, &self.panel) {
            (Some(old), Some(now)) if same_menu => old.residual(now, choice_str),
            _ => None,
        };
        Some(Sample {
            choice,
            net,
            same_menu,
            residual,
            progress: before.gap.zip(self.gap),
            checkpoints: before.checkpoint.zip(self.checkpoint),
            measured: self
                .estimate
                .zip(before.estimate)
                .and_then(|(now, old)| now.delta(old, choice_str)),
            changed: false,
        })
    }
}

#[derive(Clone)]
struct Sample {
    choice: ShortStr,
    net: SmallPairs<i128>,
    same_menu: bool,
    residual: Option<Residual>,
    progress: Option<(Gap, Gap)>,
    checkpoints: Option<(Checkpoint, Checkpoint)>,
    measured: Option<(i64, i64)>,
    // Keep the boundary when the contradicting older sample rolls off.
    changed: bool,
}

#[derive(Clone, Default)]
pub(crate) struct Steps {
    last: Option<Reading>,
    recent: VecDeque<Sample>,
    // Keep the basis of this turn's review separate from its new projection.
    // Polls and lease refreshes must not compare a prediction with itself.
    prior: Option<Forecast>,
    forecast: Option<Forecast>,
}

pub(crate) enum AskSteps<'a> {
    Empty,
    Borrowed(&'a Steps),
    Advanced(Steps),
}

impl<'a> AskSteps<'a> {
    pub(crate) fn risk(&self) -> Option<crate::field_hint::Risk<'_>> {
        match self {
            Self::Empty => None,
            Self::Borrowed(s) => s.risk(),
            Self::Advanced(s) => s.risk(),
        }
    }

    pub(crate) fn review(
        &self,
        board: &DecisionBoard,
        decision: Decision,
    ) -> (Decision, Option<String>) {
        match self {
            Self::Empty => (decision, None),
            Self::Borrowed(s) => s.review_readonly(board, decision),
            Self::Advanced(s) => s.review_readonly(board, decision),
        }
    }
}

impl Steps {
    pub(crate) fn ask_view(&self, board: &DecisionBoard) -> AskSteps<'_> {
        if self
            .last
            .as_ref()
            .is_some_and(|old| old.matches_settled(board))
        {
            return AskSteps::Borrowed(self);
        }
        let Some(now) = Reading::read(board) else {
            return AskSteps::Empty;
        };
        let Some(old) = &self.last else {
            return AskSteps::Empty;
        };
        if old.frame.turn == now.frame.turn && old.frame.rev <= now.frame.rev {
            let mut now_cmp = now;
            now_cmp.frame.rev = old.frame.rev;
            return if *old == now_cmp {
                AskSteps::Borrowed(self)
            } else {
                AskSteps::Empty
            };
        }
        let Some(mut sample) = now.after(old) else {
            return AskSteps::Empty;
        };
        let skip = usize::from(self.recent.len() == WINDOW);
        let kept = self.recent.len() - skip;
        let mut recent = VecDeque::with_capacity(kept + 1);
        recent.extend(self.recent.iter().skip(skip).cloned());
        sample.changed = sample.starts_segment(&recent);
        let prior = if sample.same_menu && sample.measured.is_some() && !sample.changed {
            self.forecast
        } else {
            None
        };
        recent.push_back(sample);
        AskSteps::Advanced(Self {
            last: Some(now),
            recent,
            prior,
            forecast: None,
        })
    }

    pub(crate) fn observe(&mut self, board: &DecisionBoard) {
        let Some(now) = Reading::read(board) else {
            *self = Self::default();
            return;
        };
        if let Some(old) = &mut self.last {
            // A lease-only refresh must not count twice or lose the sample.
            if old.frame.turn == now.frame.turn && old.frame.rev <= now.frame.rev {
                old.frame.rev = now.frame.rev;
                if *old == now {
                    return;
                }
            }
            self.prior = None;
            let forecast = self.forecast.take();
            if let Some(mut sample) = now.after(old) {
                if self.recent.len() == WINDOW {
                    self.recent.pop_front();
                }
                sample.changed = sample.starts_segment(&self.recent);
                if sample.same_menu && sample.measured.is_some() && !sample.changed {
                    self.prior = forecast;
                }
                self.recent.push_back(sample);
            } else {
                self.recent.clear();
            }
        }
        self.last = Some(now);
    }

    // Break the run at the first change in state, menu or evidence.
    // Unmodeled inputs within it neither block a button nor erase a stall.
    fn stalled(
        &self,
        in_scope: impl Fn(&Sample) -> bool,
        counts: impl Fn(&Sample) -> bool,
    ) -> Vec<&str> {
        let mut once = [""; WINDOW];
        let mut once_len = 0usize;
        let mut blocked = Vec::new();
        for sample in self
            .recent
            .iter()
            .rev()
            .take_while(|s| s.same_menu && s.net.is_empty() && in_scope(s))
            .filter(|s| counts(s))
        {
            let name = sample.choice.as_str();
            if !once[..once_len].contains(&name) {
                once[once_len] = name;
                once_len += 1;
            } else if !blocked.contains(&name) {
                blocked.push(name);
            }
        }
        blocked
    }

    fn review_inner(
        &self,
        board: &DecisionBoard,
        decision: Decision,
    ) -> (Decision, Option<String>, Option<Forecast>) {
        let Some(last) = self.recent.back() else {
            return (decision, None, None);
        };
        let legal = &board.frame.legal;
        if board.has_preview() {
            return (decision, None, None);
        }
        // A one-shot prerequisite often disappears from the new menu.
        // after() verified the old menu. History may suspend a stalled
        // suggestion, never grant a new action or skip a prerequisite.
        if let Some((before, now)) = last.checkpoints {
            let note = (!matches!(decision, Decision::Silent))
                .then(|| now.transition(before, &last.net).into());
            if let Decision::Suggest(a) = &decision {
                let blocked = self.stalled(
                    |s| s.checkpoints == Some((now, now)),
                    |s| s.choice == a.choice,
                );
                if !blocked.is_empty() {
                    return (
                        Decision::Hold(format!(
                            "同一阶段已按两次「{}」，公开读数都没变，先暂停重复操作。",
                            a.choice
                        )),
                        note,
                        None,
                    );
                }
            }
            return (decision, note, None);
        }
        if !legal.iter().any(|s| s == last.choice.as_str()) {
            return (decision, None, None);
        }
        if let Some(gaps) = last.progress {
            let (decision, mut note) =
                self.review_progress(board, decision, last.choice.as_str(), gaps);
            if let Some(extra) = self.residual_note(&decision) {
                note.get_or_insert_with(String::new).push_str(&extra);
            }
            return (decision, note, None);
        }
        if matches!(decision, Decision::Silent) {
            return (decision, None, None);
        }
        // A whole-turn estimate is a local explanation, not permission to
        // promote a refusal into a card. Never copy it into proactive text.
        if matches!(decision, Decision::Hold(_)) {
            if let Some((note, forecast)) = self.estimate(legal) {
                return (decision, Some(note), forecast);
            }
        }
        // Without an explicit goal model there is no replacement choice.
        if matches!(&decision, Decision::Suggest(a) if a.reason == "first_current_legal_choice" && a.choice == last.choice.as_str())
            && legal.len() > 1
            && self.recent.len() >= 2
            && self
                .recent
                .iter()
                .rev()
                .take(2)
                .all(|s| s.choice == last.choice && s.net.is_empty() && s.same_menu)
        {
            return (Decision::Hold(format!(
                "连续两次按「{}」，整拍结算后的公开读数和选项都没变。可能还要等时机，先不建议重复操作。", last.choice
            )), None, None);
        }
        (decision, Some(self.describe(last)), None)
    }

    pub(crate) fn review(
        &mut self,
        board: &DecisionBoard,
        decision: Decision,
    ) -> (Decision, Option<String>) {
        let (decision, note, forecast) = self.review_inner(board, decision);
        self.forecast = forecast;
        (decision, note)
    }

    pub(crate) fn review_readonly(
        &self,
        board: &DecisionBoard,
        decision: Decision,
    ) -> (Decision, Option<String>) {
        let (decision, note, _) = self.review_inner(board, decision);
        (decision, note)
    }

    fn describe(&self, last: &Sample) -> String {
        let mut times = 0;
        let mut consistent = true;
        for sample in self.recent.iter().filter(|s| s.choice == last.choice) {
            times += 1;
            consistent &= sample.net == last.net;
        }
        let mut out = String::with_capacity(96);
        let _ = write!(out, "最近观察到 {times} 次「{}」，", last.choice);
        if !consistent {
            out.push_str("各次公开读数的净变化不一致");
        } else if last.net.is_empty() {
            out.push_str("公开读数没有净变化");
        } else {
            if times != 1 {
                out.push_str("每次");
            }
            out.push_str("净变化：");
            for (i, (k, d)) in last.net.iter().take(2).enumerate() {
                if i > 0 {
                    out.push('、');
                }
                let _ = write!(out, "{k} {d:+}");
            }
            if last.net.len() > 2 {
                out.push_str("等");
            }
        }
        out.push_str("。这是整拍结算，含环境影响，不代表下次结果。");
        out
    }
}
