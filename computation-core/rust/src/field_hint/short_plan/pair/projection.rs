//! A single public panel, not a learned world model. Keep the unadjusted
//! one-step prediction for each eligible player button until the next sample.
//! The stress scenario is separate; never learn from a corrected prediction.
use super::model::{Band, Effect, InlineVec, Model, Readings, MAX_ACTIONS, WIDTH};
use crate::short_str::ShortStr;
use std::fmt::Write;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Branch {
    events: u8,
    windows: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Residual {
    branch: Branch,
    delta: Readings,
}

impl Residual {
    pub fn zero(self) -> bool {
        self.delta == [0; WIDTH]
    }

    pub fn same_branch(self, other: Self) -> bool {
        self.branch == other.branch
    }

    pub(super) fn project(self, settled: Readings, events: u8, windows: u8) -> Option<Readings> {
        if self.branch == (Branch { events, windows }) {
            Effect::Add(self.delta).apply(settled)
        } else {
            Some(settled)
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Prediction {
    button: ShortStr,
    branch: Branch,
    expected: Readings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct PanelProjection {
    labels: InlineVec<ShortStr, WIDTH>,
    actual: Readings,
    predictions: InlineVec<Prediction, MAX_ACTIONS>,
    limits: [Option<Band>; WIDTH],
}

impl PanelProjection {
    pub(super) fn read(model: &Model, legal: &[String]) -> Option<Self> {
        if !model.conditional() {
            return None;
        }
        let turn = model.turn.checked_add(1)?;
        let windows = model.window_mask(turn);
        let mut limits = [None; WIDTH];
        for w in &model.windows {
            if w.contains_turn(turn) {
                limits[w.check.index] = Some(w.check.limit);
            }
        }
        let mut predictions: InlineVec<Prediction, MAX_ACTIONS> = InlineVec::default();
        for action in &model.actions {
            if !legal.iter().any(|name| name == action.name) {
                continue;
            }
            let Some((expected, events)) = model.settle(action, model.start) else {
                continue;
            };
            if model.allowed(turn, &expected) {
                predictions.push(Prediction {
                    button: ShortStr::try_new(action.name)?,
                    branch: Branch { events, windows },
                    expected,
                });
            }
        }
        let mut labels: InlineVec<ShortStr, WIDTH> = InlineVec::default();
        for &k in &model.keys {
            labels.push(ShortStr::try_new(k)?);
        }
        Some(Self {
            labels,
            actual: model.start,
            predictions,
            limits,
        })
    }

    fn prediction(&self, button: &str) -> Option<&Prediction> {
        self.predictions.iter().find(|p| p.button == button)
    }

    // Reading::after has already checked the scene, unchanged objective
    // (including gauge order), consecutive turns, menu and actual button.
    pub fn residual(&self, now: &Self, button: &str) -> Option<Residual> {
        let p = self.prediction(button)?;
        Some(Residual {
            branch: p.branch,
            delta: std::array::from_fn(|i| now.actual[i] - p.expected[i]),
        })
    }

    pub fn comparable(&self, button: &str, residual: Residual) -> bool {
        self.prediction(button)
            .is_some_and(|p| p.branch == residual.branch)
    }

    pub fn offsets(&self, residual: Residual) -> String {
        let mut out = String::with_capacity(32);
        for (name, change) in self.labels.iter().zip(residual.delta) {
            if change != 0 {
                if !out.is_empty() {
                    out.push('，');
                }
                let _ = write!(out, "{name}{change:+}");
            }
        }
        out
    }

    pub fn adjusted_values(&self, button: &str, residual: Residual) -> Option<Readings> {
        let p = self.prediction(button)?;
        let values = residual.project(p.expected, p.branch.events, p.branch.windows)?;
        self.limits
            .iter()
            .zip(values)
            .all(|(limit, n)| limit.is_none_or(|b| b.distance(n) == 0))
            .then_some(values)
    }

    pub fn adjustment(&self, button: &str, residual: Residual) -> Option<String> {
        let values = self.adjusted_values(button, residual)?;
        let mut out = String::with_capacity(96);
        for (name, change) in self.labels.iter().zip(residual.delta) {
            if change != 0 {
                if !out.is_empty() {
                    out.push('，');
                }
                let _ = write!(out, "{name}{change:+}");
            }
        }
        out.push_str("。若偏差延续，本拍修正估计：");
        for (i, (name, value)) in self.labels.iter().zip(values).enumerate() {
            if i > 0 {
                out.push('，');
            }
            let _ = write!(out, "{name}={value}");
        }
        out.push('。');
        Some(out)
    }
}
