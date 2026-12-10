use super::ProviderSession;
use crate::provider::{PlanOutput, PlannedStep};
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

pub(super) struct GoalFence<'a> {
    session: &'a Arc<Mutex<ProviderSession>>,
    generation: u64,
    epoch: u64,
}

impl<'a> GoalFence<'a> {
    pub(super) fn new(
        session: &'a Arc<Mutex<ProviderSession>>,
        generation: u64,
        epoch: u64,
    ) -> Self {
        Self {
            session,
            generation,
            epoch,
        }
    }

    fn matches(&self, s: &ProviderSession) -> bool {
        s.state == "active"
            && s.goal_generation == self.generation
            && (self.epoch == 0 || s.memory_epoch == self.epoch)
    }

    pub(super) fn is_live(&self) -> bool {
        self.session.lock().is_ok_and(|s| self.matches(&s))
    }

    pub(super) fn fenced_send(
        &self,
        send: impl FnOnce() -> bool + Send + 'static,
    ) -> JoinHandle<bool> {
        let session = Arc::clone(self.session);
        let (generation, epoch) = (self.generation, self.epoch);
        std::thread::spawn(move || GoalFence::new(&session, generation, epoch).is_live() && send())
    }

    pub(super) fn set_queue(&self, queue_id: String) -> bool {
        let Ok(mut s) = self.session.lock() else {
            return false;
        };
        if !self.matches(&s) {
            return false;
        }
        s.active_goal_queue_id = Some(queue_id);
        true
    }

    pub(super) fn settle_queue(&self, cancelled: bool) -> bool {
        let Ok(mut s) = self.session.lock() else {
            return false;
        };
        if !self.matches(&s) {
            return false;
        }
        if cancelled {
            interrupt_goal(&mut s);
            return false;
        }
        s.active_goal_queue_id = None;
        true
    }
}

pub(super) fn interrupt_goal(s: &mut ProviderSession) {
    s.goal_generation += 1;
    s.active_goal_round = 0;
    s.active_goal_objective = None;
    s.active_goal_queue_id = None;
}

// Confirmation can overlap the original goal's final cleanup. Its ownership
// must not be erased by that goal's flight guard or clear a newer player's goal.
pub(super) struct ConfirmationFlightGuard {
    pub(super) arc_s: Arc<Mutex<ProviderSession>>,
    pub(super) queue_id: String,
}

impl Drop for ConfirmationFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut s) = self.arc_s.lock() {
            s.active_goals_in_flight = s.active_goals_in_flight.saturating_sub(1);
            if s.confirmation_queue_id.as_deref() == Some(&self.queue_id) {
                s.confirmation_queue_id = None;
            }
            s.last_active_ms = super::now_ms();
        }
    }
}

#[derive(Default)]
pub(super) struct ChatDeliveries {
    pending: Vec<(Option<String>, JoinHandle<bool>)>,
    pub(super) any_delivered: bool,
    pub(super) delivered_reply: Option<String>,
}

impl ChatDeliveries {
    pub(super) fn track(&mut self, text: &str, worker: JoinHandle<bool>) {
        let text = text.trim();
        let substantive = !text.is_empty() && !text.starts_with('⚡');
        self.pending
            .push((substantive.then(|| text.to_owned()), worker));
    }

    pub(super) fn suppress_confirmation(&mut self) -> bool {
        // Check real delivery, not merely whether a worker was started. Do not wait
        // for reflexes or for other replies once one substantive send succeeded.
        while self.delivered_reply.is_none() {
            let Some(index) = self.pending.iter().position(|(text, _)| text.is_some()) else {
                break;
            };
            let (text, worker) = self.pending.remove(index);
            if worker.join().unwrap_or(false) {
                self.any_delivered = true;
                self.delivered_reply = text;
            }
        }
        self.delivered_reply.is_some()
    }

    pub(super) fn finish(&mut self) {
        for (text, worker) in self.pending.drain(..) {
            if worker.join().unwrap_or(false) {
                self.any_delivered = true;
                if text.is_some() {
                    self.delivered_reply = text;
                }
            }
        }
    }
}

#[derive(PartialEq)]
pub(super) struct EvidenceSignature {
    pub(super) observation_count: u64,
    pub(super) cold_entry_count: usize,
    pub(super) active_methods: Value,
}

struct SettledTransition {
    before_brief: Value,
    first_step: PlannedStep,
    after_brief: Value,
    evidence_sig: EvidenceSignature,
    unproductive: bool,
}

#[derive(Default)]
pub(super) struct GoalProgress {
    settled: VecDeque<SettledTransition>,
}

impl GoalProgress {
    pub(super) fn repeats_stall(
        &self,
        brief: &Value,
        first_step: &PlannedStep,
        sig: &EvidenceSignature,
    ) -> bool {
        self.settled.iter().any(|t| {
            t.unproductive
                && &t.before_brief == brief
                && &t.first_step == first_step
                && &t.evidence_sig == sig
        })
    }

    pub(super) fn record_settlement(
        &mut self,
        before: Value,
        first_step: &PlannedStep,
        after: &Value,
        before_sig: EvidenceSignature,
        after_sig: &EvidenceSignature,
        soft_noop: bool,
    ) -> Option<&'static str> {
        if &before_sig != after_sig || !before.is_object() || !after.is_object() {
            self.settled.clear();
            return None;
        }
        // Only identify a loop across a continuous chain of settled transitions.
        // An intervening external change cannot establish that the queue caused the return.
        if self
            .settled
            .back()
            .is_some_and(|last| last.after_brief != before || last.evidence_sig != before_sig)
        {
            self.settled.clear();
        }
        let no_change = &before == after;
        let cycle_start = (!no_change)
            .then(|| self.settled.iter().rposition(|t| &t.before_brief == after))
            .flatten();
        if let Some(start) = cycle_start {
            for t in self.settled.iter_mut().skip(start) {
                t.unproductive = true;
            }
        }
        let unproductive = no_change || cycle_start.is_some();
        if self.settled.len() == 8 {
            self.settled.pop_front();
        }
        self.settled.push_back(SettledTransition {
            before_brief: before,
            first_step: first_step.clone(),
            after_brief: after.clone(),
            evidence_sig: before_sig,
            unproductive,
        });
        if cycle_start.is_some() {
            Some("已回到此前状态且没有新证据，请选择不同的有效步骤。")
        } else if no_change && soft_noop {
            Some("回执显示步骤受阻，且状态和证据未变；请改用不同的步骤。")
        } else if no_change {
            Some("步骤结算后状态和证据未变，请重新规划，不要原样重复。")
        } else {
            None
        }
    }
}

pub(super) fn has_complete_receipts(receipts: &[Value], steps: &[PlannedStep]) -> bool {
    if receipts.len() != steps.len() {
        return false;
    }
    let mut seen = 0u32;
    for receipt in receipts {
        let Some(index) = receipt["step_index"].as_u64().filter(|&i| i < 32) else {
            return false;
        };
        let Some(step) = steps.get(index as usize) else {
            return false;
        };
        let bit = 1 << index;
        if seen & bit != 0
            || receipt["state"].as_str() != Some("succeeded")
            || receipt["method_id"].as_str() != Some(step.method_id.as_str())
            || receipt["actor"].as_str() != Some(step.actor.as_str())
        {
            return false;
        }
        seen |= bit;
    }
    true
}

pub(super) fn round_needs_post_verify(
    plan: &PlanOutput,
    dispatched: usize,
    receipts: &[Value],
    complete_receipts: bool,
    start_brief: &Value,
    end_brief: &Value,
) -> bool {
    plan.goal_status != "completed"
        || !plan.context_queries.is_empty()
        || !(1..=16).contains(&dispatched)
        || dispatched != plan.steps.len()
        || receipts.len() != dispatched
        || !complete_receipts
        || !start_brief.is_object()
        || !end_brief.is_object()
        || start_brief == end_brief
        || receipts
            .iter()
            .any(|receipt| soft_blocked(&receipt["effect_summary"]))
}

pub(super) fn soft_blocked(effect: &Value) -> bool {
    ["bumped", "blocked", "failed"]
        .iter()
        .any(|key| effect[*key] == true)
        || ["moved", "changed", "succeeded"]
            .iter()
            .any(|key| effect[*key] == false)
        || match &effect["error"] {
            Value::Null | Value::Bool(false) => false,
            Value::String(value) => !value.trim().is_empty(),
            Value::Array(value) => !value.is_empty(),
            Value::Object(value) => !value.is_empty(),
            _ => true,
        }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_confirmed_substantive_text_is_remembered() {
        let mut delivery = ChatDeliveries::default();
        for (text, success) in [
            ("⚡ ack", true),
            ("first answer", true),
            ("updated answer", true),
            ("not delivered", false),
        ] {
            delivery.track(text, std::thread::spawn(move || success));
        }
        assert!(delivery.suppress_confirmation());
        assert_eq!(delivery.delivered_reply.as_deref(), Some("first answer"));
        delivery.finish();
        assert!(delivery.any_delivered);
        assert_eq!(delivery.delivered_reply.as_deref(), Some("updated answer"));

        let mut delivery = ChatDeliveries::default();
        delivery.track("⚡ ack", std::thread::spawn(|| true));
        delivery.track("not delivered", std::thread::spawn(|| false));
        delivery.finish();
        assert!(delivery.any_delivered);
        assert_eq!(delivery.delivered_reply, None);
    }

    #[test]
    fn settlement_marks_cycles_and_noops_only_under_the_same_evidence() {
        let sig = |observations, entries, grant| EvidenceSignature {
            observation_count: observations,
            cold_entry_count: entries,
            active_methods: json!([grant]),
        };
        let step = |amount| PlannedStep {
            method_id: "#01".into(),
            actor: "player".into(),
            args: json!({"amount": amount}),
        };
        let (a, b) = (json!({"state": "a"}), json!({"state": "b"}));
        let mut progress = GoalProgress::default();
        assert!(progress
            .record_settlement(
                a.clone(),
                &step(1),
                &b,
                sig(0, 0, "ready"),
                &sig(0, 0, "ready"),
                false
            )
            .is_none());
        assert!(progress
            .record_settlement(
                b.clone(),
                &step(2),
                &a,
                sig(0, 0, "ready"),
                &sig(0, 0, "ready"),
                false
            )
            .is_some());
        assert!(progress.repeats_stall(&a, &step(1), &sig(0, 0, "ready")));
        assert!(progress.repeats_stall(&b, &step(2), &sig(0, 0, "ready")));
        assert!(!progress.repeats_stall(&a, &step(3), &sig(0, 0, "ready")));
        for changed in [sig(1, 0, "ready"), sig(0, 1, "ready"), sig(0, 0, "staged")] {
            assert!(!progress.repeats_stall(&a, &step(1), &changed));
        }
        assert!(progress
            .record_settlement(
                a.clone(),
                &step(3),
                &a,
                sig(0, 0, "ready"),
                &sig(1, 0, "ready"),
                true
            )
            .is_none());
        assert!(progress
            .record_settlement(
                a.clone(),
                &step(3),
                &a,
                sig(1, 0, "ready"),
                &sig(1, 0, "ready"),
                true
            )
            .is_some());
        assert!(progress.repeats_stall(&a, &step(3), &sig(1, 0, "ready")));
        for n in 0..10 {
            progress.record_settlement(
                a.clone(),
                &step(n),
                &a,
                sig(1, 0, "ready"),
                &sig(1, 0, "ready"),
                false,
            );
        }
        assert_eq!(progress.settled.len(), 8);
        assert!(!progress.repeats_stall(&a, &step(0), &sig(1, 0, "ready")));
    }

    #[test]
    fn only_a_proven_short_round_skips_verification() {
        let step = PlannedStep {
            method_id: "#01".into(),
            actor: "player".into(),
            args: json!({}),
        };
        let mut plan = PlanOutput {
            intent_summary: String::new(),
            plan_summary: String::new(),
            goal_status: "completed".into(),
            reply_text: None,
            audience: "player_only".into(),
            memory_note: None,
            steps: vec![step.clone()],
            context_queries: Vec::new(),
            handoff: None,
            usage: Default::default(),
        };
        let before = json!({"phase": 1});
        let after = json!({"phase": 2});
        let mut receipts = vec![json!({
            "step_index": 0, "method_id": "#01", "actor": "player",
            "state": "succeeded", "effect_summary": {"changed": true}
        })];
        let needs_verify = |plan: &PlanOutput, receipts: &[Value], end: &Value| {
            round_needs_post_verify(
                plan,
                receipts.len(),
                receipts,
                has_complete_receipts(receipts, std::slice::from_ref(&step)),
                &before,
                end,
            )
        };
        assert!(!needs_verify(&plan, &receipts, &after));
        assert!(needs_verify(&plan, &receipts, &before));
        assert!(needs_verify(&plan, &[], &after));
        for (field, value) in [
            ("actor", json!("companion")),
            ("method_id", json!("#other")),
            ("step_index", json!(1)),
            ("state", json!("failed")),
        ] {
            let mut mismatched = receipts.clone();
            mismatched[0][field] = value;
            assert!(needs_verify(&plan, &mismatched, &after), "{field}");
        }
        for effect in [
            json!({"bumped": true}),
            json!({"blocked": true}),
            json!({"failed": true}),
            json!({"moved": false}),
            json!({"changed": false}),
            json!({"succeeded": false}),
            json!({"error": "unavailable"}),
        ] {
            receipts[0]["effect_summary"] = effect;
            assert!(needs_verify(&plan, &receipts, &after));
        }
        receipts[0]["effect_summary"] = json!({"changed": true, "error": ""});
        plan.context_queries.push(Default::default());
        assert!(needs_verify(&plan, &receipts, &after));
        plan.context_queries.clear();
        assert!(!needs_verify(&plan, &receipts, &after));
        let duplicate = [receipts[0].clone(), receipts[0].clone()];
        assert!(!has_complete_receipts(
            &duplicate,
            &[step.clone(), step.clone()]
        ));
        for (dispatched, expected) in [(16, false), (17, true)] {
            plan.steps = vec![step.clone(); dispatched];
            let full_receipts: Vec<_> = (0..dispatched)
                .map(|index| {
                    let mut receipt = receipts[0].clone();
                    receipt["step_index"] = json!(index);
                    receipt
                })
                .collect();
            let complete = has_complete_receipts(&full_receipts, &plan.steps);
            assert!(complete);
            assert_eq!(
                round_needs_post_verify(
                    &plan,
                    dispatched,
                    &full_receipts,
                    complete,
                    &before,
                    &after,
                ),
                expected
            );
        }
    }

    #[test]
    fn confirmation_suppression_requires_successful_substantive_delivery() {
        let mut chats = ChatDeliveries::default();
        chats.track("⚡ 收到", std::thread::spawn(|| true));
        chats.track("计划已说明", std::thread::spawn(|| false));
        assert!(!chats.suppress_confirmation());
        chats.track("计划已说明", std::thread::spawn(|| true));
        assert!(chats.suppress_confirmation());
        chats.finish();
        assert!(chats.any_delivered);
    }
}
