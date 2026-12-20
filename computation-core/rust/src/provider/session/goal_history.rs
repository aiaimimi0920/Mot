//! Receipt history belongs to one invocation, never to a session or the game context.
use super::goal_flow::{has_complete_receipts, receipts_match_steps, soft_blocked};
use crate::provider::{
    llm::{bounded_example, receipt_window},
    PlannedStep,
};
use serde_json::{json, Value};

#[cfg(test)]
#[path = "goal_history_tests.rs"]
mod tests;

#[derive(Clone, Copy, PartialEq)]
enum Outcome {
    Executed,
    Obstructed,
    Failed,
    Unverified,
}

#[derive(Debug, PartialEq)]
pub(super) enum Settlement {
    Complete,
    FailedAt(usize),
    Unverified,
}

// A terminal receipt can omit its projection (for example, when the
// player went offline). If attached, it must belong to this session's slot.
pub(super) fn matches_submission(receipt: &Value, queue_id: &str, slot_id: &str) -> bool {
    let latest = &receipt["latest_context"];
    receipt["queue_id"] == queue_id && (latest.is_null() || latest["slot_id"] == slot_id)
}

pub(super) fn outcome_memory(row: &Value) -> Option<String> {
    let effect = row["effect_summary"].as_object()?;
    if row["state"] != "succeeded" || effect.is_empty() {
        return None;
    }
    let text = json!({"observed_outcome":{
        "m":row["method_id"], "args":row["args"], "eff":effect,
    }})
    .to_string();
    (text.len() <= 380).then_some(text)
}

// The Hub aborts the remainder on the first failure. An aborted step
// alone does not say that the action was attempted, much less that it failed.
fn failed_index(rows: &[Value], steps: &[PlannedStep]) -> Option<usize> {
    if !receipts_match_steps(rows, steps) {
        return None;
    }
    let index = rows.iter().find(|row| row["state"] == "failed")?["step_index"].as_u64()?;
    let mut preceding = 0;
    for row in rows {
        let pos = row["step_index"].as_u64()?;
        if pos < index && row["state"] == "succeeded" {
            preceding += 1;
        } else if pos != index
            && !(pos > index && matches!(row["state"].as_str(), Some("aborted" | "cancelled")))
        {
            return None;
        }
    }
    (preceding == index).then_some(index as usize)
}

pub(super) struct ReceiptSnapshot {
    pub(super) recent: Vec<Value>,
    pub(super) earlier: Option<Value>,
}

#[derive(Default)]
pub(super) struct GoalHistory {
    // Retain the original rows for exact diagnostic deduplication, not for
    // replay into every model request.
    rows: Vec<(Value, Outcome)>,
    earlier: Earlier,
    pub(super) diagnostic_observations: u64,
}

impl GoalHistory {
    fn seen(&self, row: &Value) -> bool {
        self.rows.iter().any(|(prior, result)| {
            matches!(result, Outcome::Executed | Outcome::Obstructed)
                && ["method_id", "actor", "args", "effect_summary"]
                    .iter()
                    .all(|&key| prior[key] == row[key])
        })
    }

    // Queue identity and generation have already been fenced by the caller.
    // Only attach arguments after the entire raw batch has been correlated.
    pub(super) fn record(
        &mut self,
        receipt: &Value,
        steps: &[PlannedStep],
        round: usize,
        before: &Value,
        resident_rev: u64,
    ) -> (Settlement, Vec<Value>) {
        let latest = &receipt["latest_context"];
        let fresh = latest["epoch"].as_u64().is_some_and(|epoch| epoch > 0)
            && latest["epoch"] == before["epoch"]
            && latest["state_brief"].is_object()
            && before["rev"]
                .as_u64()
                .zip(latest["rev"].as_u64())
                .is_some_and(|(before, after)| after >= before.max(resident_rev));
        let raw = receipt["step_receipts"].as_array();
        let completed = fresh
            && receipt["queue_state"] == "completed"
            && raw.is_some_and(|items| has_complete_receipts(items, steps));
        let failed =
            if fresh && matches!(receipt["queue_state"].as_str(), Some("failed" | "aborted")) {
                raw.and_then(|items| failed_index(items, steps))
            } else {
                None
            };
        let raw = raw.map_or(&[][..], Vec::as_slice);
        if !completed && failed.is_none() {
            // Unverified entries occupy window positions, never prompt or memory
            // content. A malformed peer cannot displace more than we submitted.
            for _ in 0..raw.len().min(steps.len()) {
                self.push(Value::Null, Outcome::Unverified);
            }
            return (Settlement::Unverified, Vec::new());
        }
        let rows: Vec<_> = raw
            .iter()
            .map(|row| {
                let index = row["step_index"].as_u64().expect("correlated step") as usize;
                json!({
                    "round":round, "queue_id":receipt["queue_id"], "step_index":index,
                    "method_id":row["method_id"], "actor":row["actor"], "args":steps[index].args,
                    "state":row["state"], "effect_summary":row["effect_summary"],
                    "failure_reason":row["failure_reason"],
                })
            })
            .collect();
        if completed
            && before["state_brief"] == latest["state_brief"]
            && rows
                .iter()
                .any(|row| informative_receipt(row) && !self.seen(row))
        {
            self.diagnostic_observations += 1;
        }
        for row in &rows {
            let outcome = if completed {
                if soft_blocked(&row["effect_summary"]) {
                    Outcome::Obstructed
                } else {
                    Outcome::Executed
                }
            } else if failed.is_some() && row["state"] == "failed" {
                Outcome::Failed
            } else {
                Outcome::Unverified
            };
            self.push(row.clone(), outcome);
        }
        (
            failed.map_or(Settlement::Complete, Settlement::FailedAt),
            rows,
        )
    }

    fn push(&mut self, row: Value, outcome: Outcome) {
        self.rows.push((row, outcome));
        // The cut can fall inside a batch. Fold exactly one row when it
        // leaves the detailed window, not the whole batch or round.
        let cut = self.rows.len() - receipt_window(&self.rows).len();
        if cut > 0 {
            let (row, result) = &self.rows[cut - 1];
            self.earlier.include(cut, row, *result);
        }
    }

    pub(super) fn snapshot(&self) -> ReceiptSnapshot {
        let tail = receipt_window(&self.rows);
        ReceiptSnapshot {
            recent: tail
                .iter()
                .filter(|(row, _)| !row.is_null())
                .map(|(row, _)| row.clone())
                .collect(),
            earlier: (tail.len() < self.rows.len()).then(|| self.earlier.summary()),
        }
    }
}

fn informative_receipt(outcome: &Value) -> bool {
    let effect = &outcome["effect_summary"];
    // A diagnostic may expose evidence in a receipt even when the visible brief is unchanged.
    // Bookkeeping and an explicit rejection are not diagnostic observations.
    !soft_blocked(
        &json!({"bumped": effect["bumped"], "blocked": effect["blocked"],
        "failed": effect["failed"], "succeeded": effect["succeeded"], "error": effect["error"]}),
    ) && effect.as_object().is_some_and(|fields| {
        fields.iter().any(|(key, value)| {
            !matches!(
                key.as_str(),
                "moved" | "changed" | "bumped" | "blocked" | "failed" | "succeeded" | "error"
            ) && !value.is_null()
        })
    })
}

#[derive(Default)]
struct Earlier {
    executed: Samples,
    obstructed: Samples,
    failed: Samples,
    unverified: usize,
}

#[derive(Default)]
struct Samples {
    count: usize,
    anchor: Option<(usize, Value)>,
    latest: Option<(usize, Value)>,
    has_observation: bool,
}

impl Earlier {
    fn include(&mut self, position: usize, row: &Value, kind: Outcome) {
        let (bucket, label) = match kind {
            Outcome::Executed => (&mut self.executed, "executed"),
            Outcome::Obstructed => (&mut self.obstructed, "obstructed"),
            Outcome::Failed => (&mut self.failed, "failed"),
            Outcome::Unverified => {
                self.unverified += 1;
                return;
            }
        };
        bucket.count += 1;
        let Some(example) = bounded_example(row, label) else {
            return;
        };
        // Preserve the first useful observation even after many routine moves,
        // and reserve independent slots for failures and soft obstructions.
        let informative = informative_receipt(row);
        if bucket.anchor.is_none() || (informative && !bucket.has_observation) {
            bucket.has_observation = informative;
            let old = bucket.anchor.replace((position, example));
            if bucket.latest.is_none() {
                bucket.latest = old;
            }
        } else {
            bucket.latest = Some((position, example));
        }
    }

    fn summary(&self) -> Value {
        let mut examples: Vec<_> = [&self.executed, &self.obstructed, &self.failed]
            .into_iter()
            .flat_map(|s| s.anchor.iter().chain(&s.latest))
            .collect();
        examples.sort_unstable_by_key(|(position, _)| *position);
        let count = self.executed.count + self.obstructed.count + self.failed.count;
        json!({
            "executed":self.executed.count, "obstructed":self.obstructed.count,
            "failed":self.failed.count, "unverified":self.unverified,
            "omitted_examples":count - examples.len(),
            "examples":examples.iter().map(|(_, row)| row).collect::<Vec<_>>(),
        })
    }
}
