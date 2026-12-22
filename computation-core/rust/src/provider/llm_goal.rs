//! Project one goal into the dynamic prompt. Neither plans nor pending steps
//! are evidence of progress; only settled outcomes belong in the history.
use super::{ActiveGoalPromptView, PlanOutput, PlannedStep, UsageMetrics};
use serde::Serialize;
use serde_json::{json, Value};

pub(in crate::provider) const NO_ACTIONS: &str = "goal_action_budget_exhausted";
pub(super) const GUIDANCE: &str = concat!(
    "\nPlan a justified subgoal within remaining_actions (including this turn). ",
    "Use the current state and this goal's receipts, not the previous plan, as evidence. ",
    "If rounds_after_this is zero, do not request context_queries or a handoff; ",
    "report a block if required evidence is missing. With zero steps left, verify only."
);
pub(super) const EARLIER_GUIDANCE: &str = concat!(
    "\n`earlier_step_outcomes` summarizes only receipts BEFORE `recent_step_outcomes` in this goal. ",
    "Examples are partial. Executed means a step ran, not that its effect persists or the goal is done. ",
    "Failed, obstructed and unverified steps prove no progress. Check current evidence before retrying or claiming completion."
);

impl ActiveGoalPromptView {
    pub(super) fn last_round(&self) -> bool {
        self.round >= self.max_rounds
    }

    pub(in crate::provider) fn step_cap(&self) -> usize {
        self.max_plan_steps
            .min(self.tempo.default_step_cap())
            .min(self.remaining_actions)
            .min(32)
    }

    pub(super) fn prompt_fields(&self, player_command: &str) -> Value {
        let mut fields = json!({
            "round": self.round,
            "rounds_after_this": self.max_rounds.saturating_sub(self.round),
            "remaining_actions": self.remaining_actions,
            "max_steps_this_round": self.step_cap(),
        });
        if player_command.is_empty() || self.objective != player_command {
            fields["objective"] = json!(self.objective);
        }
        if !self.in_flight_steps.is_empty() {
            fields["in_flight_executing_steps"] = json!(self.in_flight_steps);
        }
        if !self.plan_summary.is_empty() {
            fields["previous_plan_summary"] = json!(self.plan_summary);
        }
        if let Some(feedback) = &self.runtime_feedback {
            fields["runtime_feedback"] = json!(feedback);
        }
        fields
    }
}

pub(in crate::provider) fn receipt_window<T>(outcomes: &[T]) -> &[T] {
    &outcomes[outcomes.len().saturating_sub(32)..]
}

// Measure the actual escaped wire representation before cloning any variable
// length fields. Omit an oversized example rather than cutting a value in half.
pub(in crate::provider) fn bounded_example(row: &Value, result: &'static str) -> Option<Value> {
    #[derive(Serialize)]
    struct Example<'a> {
        round: &'a Value,
        step_index: &'a Value,
        m: &'a Value,
        actor: &'a Value,
        args: &'a Value,
        eff: &'a Value,
        result: &'static str,
    }
    let example = Example {
        round: &row["round"],
        step_index: &row["step_index"],
        m: &row["method_id"],
        actor: &row["actor"],
        args: &row["args"],
        eff: &row["effect_summary"],
        result,
    };
    let mut buffer = [0u8; 288];
    let mut wire =
        serde_json::Serializer::with_formatter(&mut buffer[..], super::PromptAngleEscaper);
    example.serialize(&mut wire).ok()?;
    Some(serde_json::to_value(example).expect("serializing a bounded receipt"))
}

pub(super) fn compact_outcomes(outcomes: &[Value]) -> Value {
    receipt_window(outcomes)
        .iter()
        .map(|o| {
            let mut item = json!({
                "m": o["method_id"], "actor": o["actor"], "args": o["args"],
                "st": o["state"], "eff": o["effect_summary"],
            });
            if let Some(round) = o["round"].as_u64() {
                item["round"] = json!(round);
            }
            item
        })
        .collect()
}

// Do not publish an unsupported answer or persist its memory note. Retain
// validated preliminary steps (possibly already streamed) and actual usage.
pub(super) fn budget_block(
    reason: &str,
    steps: Vec<PlannedStep>,
    usage: UsageMetrics,
) -> PlanOutput {
    PlanOutput {
        intent_summary: reason.into(),
        plan_summary: String::new(),
        goal_status: "blocked".into(),
        reply_text: None,
        audience: "player_only".into(),
        memory_note: None,
        steps,
        context_queries: Vec::new(),
        handoff: None,
        usage,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{parse_plan_decision, LiveStepStream, StreamPlanEvent, ThinkingTempo};
    use super::*;

    #[test]
    fn zero_actions_allows_verification_but_never_streams_or_credits_a_proposed_step() {
        let goal = ActiveGoalPromptView {
            goal_id: "fixture".into(),
            objective: "确认结果".into(),
            round: 2,
            max_rounds: 2,
            max_plan_steps: 16,
            remaining_actions: 0,
            tempo: ThinkingTempo::VerifyOnly,
            consecutive_stalls: 0,
            plan_summary: String::new(),
            runtime_feedback: None,
            in_flight_steps: Vec::new(),
            queried_cold_slices: None,
        };
        assert_eq!(goal.prompt_fields("")["max_steps_this_round"], 0);
        let parse = |raw: &str| {
            parse_plan_decision(
                raw,
                &[],
                &json!({}),
                &json!({}),
                goal.step_cap(),
                Some(&goal),
                UsageMetrics {
                    billable_calls: 1,
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let invalid = r##"{"steps":[["#01"]],"goal_status":"completed","memory_note":"already done","reply_text":"done"}"##;
        let mut stream = LiveStepStream::default();
        assert!(matches!(
            stream.advance(invalid, goal.step_cap(), |v| Ok(vec![v.clone()])),
            Some(StreamPlanEvent::StepsClosed(steps)) if steps.is_empty()
        ));
        let blocked = parse(invalid);
        assert_eq!(blocked.goal_status, "blocked");
        assert!(blocked.steps.is_empty());
        assert!(blocked.reply_text.is_none() && blocked.memory_note.is_none());
        assert_eq!(blocked.usage.billable_calls, 1);
        let verified = parse(r#"{"steps":[],"goal_status":"completed","reply_text":"已确认"}"#);
        assert_eq!(verified.goal_status, "completed");
        assert_eq!(verified.reply_text.as_deref(), Some("已确认"));
    }

    #[test]
    fn receipt_window_keeps_round_order_and_omits_transport_details() {
        let records: Vec<_> = (1..=34)
            .map(|round| {
                json!({
                    "round":round,"method_id":"#01","actor":"companion","state":"succeeded",
                    "args":{},"effect_summary":{"index":round},"queue_id":"private",
                    "failure_reason":"transport details"
                })
            })
            .collect();
        let items = compact_outcomes(&records);
        assert_eq!(items.as_array().unwrap().len(), 32);
        assert_eq!(items[0]["round"], 3);
        assert_eq!(items[31]["round"], 34);
        assert_eq!(items[31]["eff"]["index"], 34);
        assert!(items[0].get("queue_id").is_none());
        assert!(items[0].get("failure_reason").is_none());
    }
}
