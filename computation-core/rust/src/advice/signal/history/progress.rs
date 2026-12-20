//! A stalled button supplies negative evidence only. A replacement needs
//! its own complete path from the current public state, not an inferred dose.
use super::{Decision, DecisionBoard, Gap, Steps};
use crate::{
    advice::{Advice, DECLARED, GOAL_RETRY},
    field_hint::{pair_route, retry_tail, Goal},
};

pub(crate) const DETOUR: &str = "public_goal_detour";

impl Steps {
    pub(super) fn stalled_moves(&self) -> Vec<&str> {
        self.stalled(
            |s| s.progress.is_some(),
            |s| s.progress.is_some_and(|(_, now)| now.modeled_button),
        )
    }

    fn detour(board: &DecisionBoard, blocked: &[&str]) -> Option<Advice> {
        let t = board.trial()?;
        let route = pair_route(t, &board.frame.legal, blocked)?;
        let choice = board
            .frame
            .legal
            .iter()
            .find(|c| c.as_str() == route.first)?;
        let remaining = t["remaining"].as_u64()?;
        Some(Advice {
            choice: choice.clone(),
            reason: DETOUR,
            explanation: Some(format!(
                "还剩 {remaining} 拍。按当前读数和题面，有一条 {} 拍的走法，先试「{choice}」，再看结算。", route.turns
            )),
        })
    }

    // Two consecutive actual, ineffective presses, never two observations.
    // Even an intervening choice must not reset a consumed retry at this board.
    fn retry(&self, board: &DecisionBoard, blocked: &[&str]) -> Option<Advice> {
        let &[button] = blocked else { return None };
        let mut unchanged = self
            .recent
            .iter()
            .rev()
            .take_while(|s| s.same_menu && s.net.is_empty() && s.progress.is_some());
        // A full window may have forgotten an earlier probe at this state.
        if unchanged.clone().count() == super::WINDOW
            || unchanged.next()?.choice != button
            || unchanged.next()?.choice != button
            || unchanged.any(|s| s.choice == button)
        {
            return None;
        }
        let tail = retry_tail(board.trial()?, &board.frame.legal, button)?;
        let exit = if tail == 0 {
            "按题面这一步就能达标".to_owned()
        } else {
            format!("若按题面生效，之后可用 {tail} 拍完成，不必再按它")
        };
        Some(Advice {
            choice: button.into(),
            reason: GOAL_RETRY,
            explanation: Some(format!(
                "可以再试一次「{button}」。{exit}；若读数仍不变就停。"
            )),
        })
    }

    fn recovery(&self, board: &DecisionBoard, blocked: &[&str]) -> Option<Advice> {
        Self::detour(board, blocked).or_else(|| self.retry(board, blocked))
    }

    // Confirmation never changes the proposed choice. In particular, losing
    // the local evidence while the wire revision stays put invalidates the card.
    pub(crate) fn supports_recovery(
        &self,
        board: &DecisionBoard,
        choice: &str,
        reason: &str,
    ) -> bool {
        let blocked = self.stalled_moves();
        !blocked.is_empty()
            && self
                .recovery(board, &blocked)
                .is_some_and(|a| a.choice == choice && a.reason == reason)
    }

    pub(super) fn review_progress(
        &self,
        board: &DecisionBoard,
        decision: Decision,
        choice: &str,
        (prior, now): (Gap, Gap),
    ) -> (Decision, Option<String>) {
        let note = match now.goal {
            Goal::Resources => format!(
                "按「{choice}」后，各表到目标范围的总差距从 {} 变为 {}。这是整拍结算，不是剩余步数。", prior.amount, now.amount
            ),
            Goal::Readings => format!(
                "按「{choice}」后，两表与目标的总差距从 {} 变为 {}。这是整拍结算，不是剩余步数。", prior.amount, now.amount
            ),
            Goal::Lights => format!(
                "按「{choice}」后，整拍结算的错位数从 {} 块板变为 {} 块板。双联会同时翻两板，错位数不一定等于剩余步数。", prior.amount, now.amount
            ),
            Goal::Balance => {
                let trend = match now.amount.cmp(&prior.amount) {
                    std::cmp::Ordering::Less => "更接近目标了",
                    std::cmp::Ordering::Greater => "离目标更远了",
                    std::cmp::Ordering::Equal => "目标差距没变",
                };
                format!(
                    "按「{choice}」后，{trend}。上拍差 {} 箱，现在差 {} 箱。这是整拍结算。", prior.amount, now.amount
                )
            }
        };
        if matches!(decision, Decision::Silent) {
            let why = if now.amount == 0 {
                "当前读数已符合目标，等游戏确认结果。"
            } else {
                "按剩余回合和当前可用操作，找不到能核实的完整路线。"
            };
            return (Decision::Hold(why.into()), Some(note));
        }
        if !matches!(&decision, Decision::Suggest(a) if matches!(a.reason, "public_short_plan" | DECLARED))
        {
            return (decision, Some(note));
        }
        let blocked = self.stalled_moves();
        if blocked.is_empty() {
            return (decision, Some(note));
        }
        let names = blocked.join("、");
        let why = format!("在同一局面按「{names}」至少两次，整拍结算后公开读数都没变，暂时避开。");
        match self.recovery(board, &blocked) {
            Some(advice) if advice.reason == GOAL_RETRY => (
                Decision::Suggest(advice),
                Some("连续两次读数没变。没找到完全绕开的走法，按题面还有一次试错余量。".into()),
            ),
            Some(advice) => (Decision::Suggest(advice), Some(why)),
            None => (
                Decision::Hold(format!(
                    "{why}剩余回合内找不到能核实的替代路线，先不建议操作。"
                )),
                None,
            ),
        }
    }
}
