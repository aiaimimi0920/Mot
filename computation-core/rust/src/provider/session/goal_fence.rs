//! Goal ownership, round admission and cleanup share the same session identity.
use super::{now_ms, CoreEndpoint, ProviderSession};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

// The same identity must travel with detached planners as well as delivery workers.
#[derive(Clone)]
pub(super) struct GoalFence {
    session: Arc<Mutex<ProviderSession>>,
    generation: u64,
    epoch: u64,
}

impl GoalFence {
    pub(super) fn new(session: &Arc<Mutex<ProviderSession>>, generation: u64, epoch: u64) -> Self {
        Self {
            session: Arc::clone(session),
            generation,
            epoch,
        }
    }

    pub(super) fn matches(&self, s: &ProviderSession) -> bool {
        s.state == "active"
            && s.goal_generation == self.generation
            && (self.epoch == 0 || s.memory_epoch == self.epoch)
    }

    pub(super) fn is_live(&self) -> bool {
        self.session.lock().is_ok_and(|s| self.matches(&s))
    }

    pub(super) fn is_planning(&self) -> bool {
        // A finished goal can retain its generation. It no longer owns a follow-up.
        self.session
            .lock()
            .is_ok_and(|s| self.matches(&s) && s.active_goal_objective.is_some())
    }

    pub(super) fn can_reuse_snapshot(&self, snapshot: &Value) -> bool {
        self.session.lock().is_ok_and(|s| {
            self.matches(&s)
                && s.active_goal_objective.is_some()
                && snapshot["epoch"].as_u64() == Some(self.epoch)
                && s.context().is_some_and(|latest| {
                    latest["epoch"].as_u64() == Some(self.epoch)
                        && latest["rev"]
                            .as_u64()
                            .is_some_and(|rev| rev > 0 && snapshot["rev"].as_u64() == Some(rev))
                })
        })
    }

    /// Pull without holding the session lock. At the handoff, choose the newest
    /// snapshot under the same lock that admits this round. An older pull must
    /// never roll back an intervening push, even for the following round.
    pub(super) fn refresh_round(
        &self,
        endpoint: &CoreEndpoint,
        session_id: &str,
        round: usize,
        previous_steps: usize,
        base_rev: u64,
        context: &mut Value,
    ) -> Result<bool, String> {
        let lock = || {
            self.session
                .lock()
                .map_err(|_| "session_poisoned".to_owned())
        };
        let mut s = lock()?;
        if !self.matches(&s) || context["epoch"].as_u64().unwrap_or(0) != self.epoch {
            return Ok(false);
        }
        let resident = s
            .context()
            .filter(|ctx| ctx["epoch"].as_u64() == Some(self.epoch));
        let reuse_relay = previous_steps == 0
            && matches!(endpoint, CoreEndpoint::Relay { .. })
            && resident.is_some();
        let newer_push = resident.is_some_and(|ctx| ctx["rev"].as_u64() > Some(base_rev));
        if !reuse_relay && !newer_push && context["rev"].as_u64() <= Some(base_rev) {
            drop(s);
            // A failed refresh still leaves the last settled snapshot usable.
            let pulled = endpoint.call_core("context.pull", Some(session_id), json!({}));
            s = lock()?;
            if !self.matches(&s) {
                return Ok(false);
            }
            if let Ok(fresh) = pulled {
                if fresh["epoch"].as_u64() != Some(self.epoch) {
                    return Ok(false);
                }
                if fresh["rev"].as_u64() >= context["rev"].as_u64() {
                    *context = fresh;
                }
            }
        }
        if let Some(latest) = s.context().filter(|ctx| {
            ctx["epoch"].as_u64() == Some(self.epoch)
                && ctx["rev"].as_u64() > context["rev"].as_u64()
        }) {
            *context = latest.clone();
        } else {
            s.set_context(context);
            if let Some(rev) = context["rev"].as_u64() {
                s.last_known_rev = rev;
            }
        }
        s.active_goal_round = round;
        Ok(true)
    }

    pub(super) fn account_model_call(
        &self,
        usage: &crate::provider::UsageMetrics,
        goal_usage: &Mutex<crate::provider::UsageMetrics>,
    ) -> Result<(), String> {
        // A completed request is billable even if its receiver has already exited.
        let mut s = self
            .session
            .lock()
            .map_err(|_| "session_poisoned".to_owned())?;
        // Same lock order as activity publication: session, then goal.
        let mut total = goal_usage.lock().map_err(|_| "goal_usage_poisoned")?;
        super::goal_activity::accumulate(&mut s.cumulative_usage, usage);
        super::goal_activity::accumulate(&mut total, usage);
        Ok(())
    }

    pub(super) fn fenced_send(
        &self,
        send: impl FnOnce() -> bool + Send + 'static,
    ) -> JoinHandle<bool> {
        let fence = self.clone();
        std::thread::spawn(move || fence.is_live() && send())
    }

    pub(super) fn set_queue(&self, queue_id: String, speculative_rev: Option<u64>) -> bool {
        let Ok(mut s) = self.session.lock() else {
            return false;
        };
        // A push can arrive while a speculative SSE batch is being validated.
        // Compare and reserve under the same lock, never across the Hub RPC.
        if !self.matches(&s) || speculative_rev.is_some_and(|rev| rev != s.last_known_rev) {
            return false;
        }
        s.active_goal_queue_id = Some(queue_id);
        true
    }

    // Capture the revision at settlement, not just at submission: a push may
    // already have superseded the snapshot (and its timeline) during the RPC.
    pub(super) fn settle_queue(&self, cancelled: bool) -> Option<u64> {
        let mut s = self.session.lock().ok()?;
        if !self.matches(&s) {
            return None;
        }
        if cancelled {
            interrupt_goal(&mut s);
            return None;
        }
        s.active_goal_queue_id = None;
        Some(s.last_known_rev)
    }
}

pub(super) fn interrupt_goal(s: &mut ProviderSession) {
    s.goal_generation += 1;
    s.finish_goal();
}

impl ProviderSession {
    pub(super) fn finish_goal(&mut self) {
        self.active_goal_round = 0;
        self.active_goal_objective = None;
        self.active_goal_queue_id = None;
    }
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
            s.last_active_ms = now_ms();
        }
    }
}

pub(super) struct ActiveGoalFlightGuard {
    pub(super) arc_s: Arc<Mutex<ProviderSession>>,
    pub(super) generation: u64,
}

impl Drop for ActiveGoalFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut s) = self.arc_s.lock() {
            s.active_goals_in_flight = s.active_goals_in_flight.saturating_sub(1);
            if s.goal_generation == self.generation {
                s.finish_goal();
            }
            s.last_active_ms = now_ms();
        }
    }
}
