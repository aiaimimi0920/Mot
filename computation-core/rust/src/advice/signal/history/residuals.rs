//! Only actual presses can support a forecast or restrict a declared route.
use super::{Decision, DecisionBoard, Residual, Steps};
use crate::{
    advice::{DECLARED, RISK_DETOUR, RISK_RECHECK},
    field_hint::{declared_route, Risk},
};

const MIN_RUN: usize = 3;

impl Steps {
    // Missing evidence, including a different player choice, breaks the run.
    fn run(&self, button: &str, skip: usize, value: Residual) -> usize {
        self.recent
            .iter()
            .rev()
            .skip(skip)
            .take_while(|s| s.choice == button && s.residual == Some(value))
            .count()
    }

    pub(crate) fn risk(&self) -> Option<Risk<'_>> {
        let last = self.recent.back()?;
        let residual = last.residual?;
        let button = last.choice.as_str();
        let count = self.run(button, 0, residual);
        if residual.zero() || count < MIN_RUN {
            return None;
        }
        let excluded = self.stalled_moves();
        // The existing stall review already removes this button everywhere.
        if excluded.contains(&button) {
            return None;
        }
        Some(Risk {
            button,
            residual,
            excluded,
            newly_detected: count == MIN_RUN,
        })
    }

    pub(crate) fn supports_risk(&self, board: &DecisionBoard, choice: &str, reason: &str) -> bool {
        let (Some(t), Some(risk)) = (board.trial(), self.risk()) else {
            return false;
        };
        declared_route(t, &board.frame.legal, Some(risk))
            .is_ok_and(|plan| plan.kind.reason() == reason && plan.first == choice)
    }

    pub(super) fn residual_note(&self, decision: &Decision) -> Option<String> {
        let Decision::Suggest(a) = decision else {
            return None;
        };
        let latest = self.recent.back()?;
        let panel = self.last.as_ref()?.panel.as_ref()?;
        let residual = latest.residual?;
        let button = &latest.choice;
        let count = self.run(button, 0, residual);
        if a.reason == RISK_DETOUR {
            let why = if panel.comparable(button, residual)
                && panel.adjusted_values(button, residual).is_none()
            {
                "这次再按可能超出读数范围或拍末限制"
            } else {
                "若偏差延续，原走法后续可能无法按时达标"
            };
            let offsets = panel.offsets(residual);
            return Some(format!("「{button}」连续 {count} 次与题面预测相差{offsets}。{why}。这条路线同时考虑了题面和偏差延续两种情况。"));
        }
        if !matches!(a.reason, DECLARED | RISK_RECHECK)
            || a.choice.as_str() != button.as_str()
            || !panel.comparable(button, residual)
        {
            return None;
        }
        if count == 1 {
            if let Some(old) = self.recent.iter().rev().nth(1).and_then(|s| s.residual) {
                if !old.zero() && residual.same_branch(old) && self.run(button, 1, old) >= MIN_RUN {
                    return Some("本拍偏差已变化，暂停修正。".into());
                }
            }
        }
        if residual.zero() {
            return None;
        }
        if count == 1 {
            return Some("本拍与题面预测不符，先观察是否重复。".into());
        }
        if count < MIN_RUN {
            return Some(format!("连续 {count} 次偏差相同，满 {MIN_RUN} 次再修正。"));
        }

        let Some(estimate) = panel.adjustment(&a.choice, residual) else {
            return Some("延续此前偏差会超出读数范围或拍末限制，先不修正。".into());
        };
        let review = if a.reason == RISK_RECHECK {
            "若恢复题面，预计比现在换路更快；若偏差延续，也有不增加拍数的走法。"
        } else {
            ""
        };
        Some(format!("连续 {count} 次与题面预测相差{estimate}{review}"))
    }
}
