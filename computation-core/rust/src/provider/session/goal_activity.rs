//! Model costs and player-visible activity have different lifetimes. Account at
//! model completion; publish only while holding the session lock for that goal.
use super::{now_ms, ActivityRecord, GoalFence, ProviderSession, ProviderStore, UsageMetrics};

pub(super) fn accumulate(total: &mut UsageMetrics, call: &UsageMetrics) {
    total.prompt_tokens += call.prompt_tokens;
    total.completion_tokens += call.completion_tokens;
    total.total_tokens += call.total_tokens;
    total.billable_calls += call.billable_calls;
    total.model.clone_from(&call.model);
    total.planner.clone_from(&call.planner);
}

impl ProviderSession {
    // Called by the round consumer, never by the detached model worker.
    // The generation check and durable write must see the same owner.
    pub(super) fn checkpoint_actions(
        &mut self,
        store: &ProviderStore,
        fence: &GoalFence,
        verified: &mut UsageMetrics,
        call: &UsageMetrics,
    ) -> Result<bool, String> {
        if !fence.matches(self) {
            return Ok(false);
        }
        accumulate(verified, call);
        if let Err(error) = store.checkpoint_actions(
            &self.tenant_id,
            &self.provider_session_id,
            &self.slot_id,
            self.goal_generation,
            verified,
        ) {
            self.state = "suspended".into();
            eprintln!("[mot-providerd] desktop_actions_unconfirmed");
            return Err(error);
        }
        Ok(true)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_goal_activity(
        &mut self,
        store: &ProviderStore,
        generation: u64,
        trigger: &str,
        intent_summary: &str,
        goal_status: &str,
        queue_id: Option<String>,
        queue_state: Option<String>,
        reply_text: Option<String>,
        steps_count: usize,
        goal_usage: &UsageMetrics,
    ) -> Result<u64, String> {
        let seq = self.next_activity_seq;
        // Under the same lock as publication. Neither a direct command nor
        // the activity poller may observe a turn before its receipt commits.
        if let Err(error) = store.stage_charge(
            &self.tenant_id,
            &self.provider_session_id,
            &self.slot_id,
            generation,
            seq,
            goal_status,
            goal_usage,
        ) {
            self.state = "suspended".into();
            eprintln!("[mot-providerd] desktop_usage_unconfirmed");
            return Err(error);
        }
        self.updated_ms = now_ms();
        self.next_activity_seq += 1;
        self.activities.push_back(ActivityRecord {
            seq,
            timestamp_ms: self.updated_ms,
            trigger: trigger.to_owned(),
            intent_summary: intent_summary.to_owned(),
            goal_status: goal_status.to_owned(),
            queue_id,
            queue_state,
            reply_text,
            steps_count,
            usage: goal_usage.clone(),
        });
        while self.activities.len() > 128 {
            self.activities.pop_front();
        }
        Ok(seq)
    }
}
