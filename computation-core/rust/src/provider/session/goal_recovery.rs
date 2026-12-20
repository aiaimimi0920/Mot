//! A rejected route is evidence about that prefix in that situation,
//! not a permanent ban on a method or on the shared approach to it.
use super::goal_flow::{soft_blocked, EvidenceSignature};
use crate::provider::PlannedStep;
use serde_json::Value;
use std::collections::VecDeque;

struct FailedRoute {
    brief: Value,
    evidence: EvidenceSignature,
    prefix: Vec<PlannedStep>,
}

#[derive(Default)]
pub(super) struct Recovery {
    routes: VecDeque<FailedRoute>,
}

#[derive(Debug, PartialEq)]
pub(super) enum Branch {
    Normal,
    Repeated,
    NeedMore,
    Checkpoint(usize),
}

impl Recovery {
    pub(super) fn remember(
        &mut self,
        brief: Value,
        evidence: EvidenceSignature,
        prefix: &[PlannedStep],
    ) {
        if !brief.is_object() {
            return;
        }
        if self.routes.len() == 8 {
            self.routes.pop_front();
        }
        self.routes.push_back(FailedRoute {
            brief,
            evidence,
            prefix: prefix.to_vec(),
        });
    }

    pub(super) fn branch(
        &self,
        brief: &Value,
        evidence: &EvidenceSignature,
        proposed: &[PlannedStep],
        can_extend: bool,
    ) -> Branch {
        let mut longest_shared = None;
        for failed in &self.routes {
            if &failed.brief != brief || &failed.evidence != evidence {
                continue;
            }
            let shared = proposed
                .iter()
                .zip(&failed.prefix)
                .take_while(|(a, b)| a == b)
                .count();
            if shared == failed.prefix.len() {
                return Branch::Repeated;
            }
            longest_shared = Some(shared.max(longest_shared.unwrap_or(0)));
        }
        match longest_shared {
            None => Branch::Normal,
            // Don't submit a partial SSE prefix until it can be distinguished
            // from an exact retry. A closed shorter plan remains legal.
            Some(n) if n == proposed.len() && can_extend => Branch::NeedMore,
            Some(n) => Branch::Checkpoint((n + 1).min(proposed.len())),
        }
    }
}

// Return the validated tail to the normal follow-up path. That path checks
// readiness against the settlement and never injects a second prerequisite.
pub(super) fn defer_tail(
    steps: &mut Vec<PlannedStep>,
    through: usize,
    pending: &mut VecDeque<Value>,
) {
    for step in steps.drain(through..).rev() {
        pending.push_front(serde_json::json!({
            "method_id":step.method_id, "actor":step.actor, "args":step.args
        }));
    }
}

pub(super) fn feedback(index: usize) -> String {
    format!(
        "按下发顺序，上一批第 {} 步失败。请核对当前局势与回执，勿假定后续已执行。条件未变时须在失败步骤或之前改道；先完成一个可核验的子目标，缺少依据时停止。", index + 1
    )
}

pub(super) fn checkpoint_feedback(checkpoint: bool, outcomes: &[Value]) -> Option<&'static str> {
    (checkpoint && outcomes.iter().any(|r| soft_blocked(&r["effect_summary"])))
        .then_some("替代路线尚未证实可行，我先暂停后续步骤。")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn compare_actor_arguments_and_longest_matching_route_only_under_same_evidence() {
        let action = |actor: &str, target| PlannedStep {
            method_id: "#01".into(),
            actor: actor.into(),
            args: json!({"target":target}),
        };
        let sig = |count| EvidenceSignature {
            observation_count: count,
            cold_entry_count: 0,
            active_methods: json!([]),
        };
        let brief = json!({"room":1});
        let first = action("companion", 1);
        let second = action("companion", 2);
        let route = [first.clone(), second.clone(), action("companion", 3)];
        let mut recovery = Recovery::default();
        recovery.remember(brief.clone(), sig(0), &route);
        recovery.remember(brief.clone(), sig(0), &[first.clone(), action("player", 2)]);
        let check = |items: &[PlannedStep]| recovery.branch(&brief, &sig(0), items, true);
        assert_eq!(check(&route), Branch::Repeated);
        assert_eq!(check(&route[..2]), Branch::NeedMore);
        assert_eq!(
            check(&[first.clone(), action("companion", 4)]),
            Branch::Checkpoint(2)
        );
        assert_eq!(
            check(&[first, second, action("player", 3)]),
            Branch::Checkpoint(3)
        );
        assert_eq!(
            recovery.branch(&brief, &sig(0), &route[..1], false),
            Branch::Checkpoint(1)
        );
        assert_eq!(
            recovery.branch(&brief, &sig(1), &route, false),
            Branch::Normal
        );
        assert_eq!(
            recovery.branch(&json!({"room":2}), &sig(0), &route, false),
            Branch::Normal
        );
    }
}
