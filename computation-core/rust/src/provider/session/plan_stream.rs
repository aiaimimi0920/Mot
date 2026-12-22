//! Per-goal planner identity stays fixed. Each new round owns its prompt snapshot;
//! neither a blocked model nor a speculative follow-up holds the session mutex.
use super::goal_history::ReceiptSnapshot;
use super::{
    ActiveGoalPromptView, AiEndpointConfig, Arc, EndpointNegotiation, GoalFence, Mutex, PlanOutput,
    ProviderStore, QueryRound, Receiver, StreamPlanEvent, ThinkingTempo, UsageMetrics, Value,
};
use crate::provider::{
    llm::{plan_with_snapshot, PlanningTurn},
    OpeningHandoff,
};
use std::sync::mpsc::channel;

// The consumer owns both the events and the right to start more work. An
// interrupted round drops both even when the goal, epoch and revision stay live.
pub(super) struct PlanStream {
    pub(super) events: Receiver<StreamPlanEvent>,
    pub(super) step_cap: usize,
    handoff: Arc<Mutex<Option<PlanStream>>>,
}

impl PlanStream {
    pub(super) fn tail_plan<'a>(
        &self,
        done: &'a Option<Result<PlanOutput, String>>,
    ) -> Result<Option<&'a PlanOutput>, String> {
        // Done follows handoff publication. Do not wait on this slot to
        // submit a still-streaming batch, or launch a second prediction.
        let Some(Ok(plan)) = done else {
            return Ok(None);
        };
        if plan.goal_status != "continue"
            || !plan.context_queries.is_empty()
            || self
                .handoff
                .lock()
                .map_err(|_| "handoff_poisoned")?
                .is_some()
        {
            return Ok(None);
        }
        Ok(Some(plan))
    }

    pub(super) fn take_handoff(&self) -> Result<Option<Self>, String> {
        Ok(self.handoff.lock().map_err(|_| "handoff_poisoned")?.take())
    }
}

pub(super) struct GoalPlanner {
    pub(super) fence: GoalFence,
    pub(super) store: Arc<ProviderStore>,
    pub(super) negotiation: Arc<EndpointNegotiation>,
    pub(super) tenant_id: String,
    pub(super) usage: Mutex<UsageMetrics>,
    pub(super) ai_override: Option<AiEndpointConfig>,
    pub(super) capabilities: Vec<Value>,
    pub(super) frozen_scope: Value,
    pub(super) command: Option<String>,
}

pub(super) struct RoundInput {
    pub(super) ai: Option<AiEndpointConfig>,
    pub(super) context: Value,
    pub(super) recalled: Vec<String>,
    pub(super) receipts: ReceiptSnapshot,
}

impl GoalPlanner {
    fn account(&self, usage: &UsageMetrics) -> Result<(), String> {
        // A slow SQLite writer must not separate the in-memory counters or
        // postpone their visibility past publication of an activity.
        let accounted = self.fence.account_model_call(usage, &self.usage);
        self.store.record_usage(&self.tenant_id, usage);
        accounted
    }

    pub(super) fn spawn(
        self: &Arc<Self>,
        input: RoundInput,
        view: ActiveGoalPromptView,
        prelaunch: bool,
        query_round: Option<QueryRound>,
    ) -> PlanStream {
        let planner = Arc::clone(self);
        let step_cap = view.step_cap();
        let (tx, events) = channel();
        let handoff = Arc::new(Mutex::new(None));
        let next = Arc::downgrade(&handoff);
        std::thread::spawn(move || {
            // Scheduling a thread is not permission to start another model call.
            // This covers ordinary, look-ahead and opening handoff workers alike.
            let wanted = || next.upgrade().is_some();
            if !planner.fence.is_planning() || !wanted() {
                let _ = tx.send(StreamPlanEvent::Done(Err(
                    "stale_goal_generation_superseded".into(),
                )));
                return;
            }
            let result = plan_with_snapshot(
                &planner.negotiation,
                input.ai.as_ref(),
                planner.ai_override.as_ref(),
                PlanningTurn {
                    capabilities: &planner.capabilities,
                    frozen_scope: &planner.frozen_scope,
                    context: &input.context,
                    active_goal: Some(&view),
                    command_override: planner.command.as_deref(),
                    recalled_memories: &input.recalled,
                    recent_outcomes: &input.receipts.recent,
                    earlier_outcomes: input.receipts.earlier.as_ref(),
                },
                |text| {
                    let _ = tx.send(StreamPlanEvent::EarlyReply(text.to_owned()));
                },
                |event| {
                    let _ = tx.send(event);
                },
            );
            if let Ok(plan) = &result {
                if let Err(error) = planner.account(&plan.usage) {
                    let _ = tx.send(StreamPlanEvent::Done(Err(error)));
                    return;
                }

                // Never keep a strong handle alive across a model or Hub call.
                if let Some(query) = query_round.filter(|_| !plan.context_queries.is_empty()) {
                    query.prefetch(&plan.context_queries, wanted);
                }
                // A new revision needs a fresh prompt via the session loop. A
                // superseded goal must not launch another model call at all.
                if prelaunch
                    && can_handoff(plan)
                    && planner.fence.can_reuse_snapshot(&input.context)
                {
                    let Some(slot) = next.upgrade() else { return };
                    let Ok(mut slot) = slot.lock() else {
                        let _ = tx.send(StreamPlanEvent::Done(Err("handoff_poisoned".into())));
                        return;
                    };
                    *slot = Some(planner.spawn(input, next_view(view, plan), false, None));
                }
            }
            let _ = tx.send(StreamPlanEvent::Done(result));
        });
        PlanStream {
            events,
            handoff,
            step_cap,
        }
    }
}

fn can_handoff(plan: &PlanOutput) -> bool {
    plan.goal_status == "continue"
        && plan.context_queries.is_empty()
        && (plan.steps.is_empty()
            || (plan.steps.len() >= 6
                && !plan
                    .steps
                    .iter()
                    .any(|step| step.args.get("target_id").is_some())))
}

fn next_view(mut view: ActiveGoalPromptView, plan: &PlanOutput) -> ActiveGoalPromptView {
    let (tempo, feedback) = opening_handoff(plan);
    view.in_flight_steps = plan
        .steps
        .iter()
        .enumerate()
        .map(|(index, step)| step.to_queue_step(index))
        .collect();
    view.round += 1;
    view.remaining_actions = view
        .remaining_actions
        .saturating_sub(view.in_flight_steps.len());
    view.tempo = tempo;
    view.consecutive_stalls = 0;
    view.plan_summary.clone_from(&plan.plan_summary);
    view.runtime_feedback = if view.in_flight_steps.is_empty() {
        feedback
    } else {
        Some("初始批次尚未确认，请仅提出前置条件已经成立的后续步骤。".to_string())
    };
    view
}

fn opening_draft_feedback(plan: &PlanOutput) -> Option<String> {
    if !plan.steps.is_empty() {
        return None;
    }
    let reply = plan.reply_text.as_deref()?.trim();
    if reply.is_empty() {
        return None;
    }
    let draft: String = reply.chars().take(240).collect();
    Some(format!(
        "Unpublished opening draft (not sent to the player; verify against current context): {draft}"
    ))
}

pub(super) fn opening_handoff(plan: &PlanOutput) -> (ThinkingTempo, Option<String>) {
    let draft = opening_draft_feedback(plan);
    if plan.handoff == Some(OpeningHandoff::Deliberate)
        && plan.steps.is_empty()
        && plan.context_queries.is_empty()
        && plan.goal_status == "continue"
    {
        (
            ThinkingTempo::DeepReflect,
            Some(draft.unwrap_or_else(|| {
                "Resolve the remaining constraints using the current evidence before emitting steps."
                    .to_owned()
            })),
        )
    } else {
        (ThinkingTempo::FastIntuition, draft)
    }
}
