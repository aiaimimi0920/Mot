//! Short-lived, delivered player dialogue. Only player questions can bind a lookup.
use super::{prompt_bounded_text, ProviderSession};
use crate::provider::memory_lookup_request as request;
use serde_json::{json, Value};
use std::sync::Mutex;

const WINDOW: usize = 3;
const MAX_BYTES: usize = 1024;

pub(super) struct DialogueTurn {
    epoch: u64,
    number_anchor: Option<NumberAnchor>,
    prompt_json: String,
}

// Only the last delivered turn owns a private projection. Never persist it or
// send it to the planner or remote ranker.
pub(super) struct NumberAnchor {
    generation: u64,
    board: Vec<u8>,
    questions: Vec<String>,
}

fn board_key(context: &Value) -> Option<Vec<u8>> {
    let [tag] = context["allowed_timeline_tags"].as_array()?.as_slice() else {
        return None;
    };
    const CAP: usize = 4096;
    let mut bytes = [0; CAP];
    let mut remaining = &mut bytes[..];
    let key = (
        context["epoch"].as_u64()?,
        context["rev"].as_u64()?,
        tag.as_str()?,
        context["state_brief"].as_object()?,
    );
    // Oversized projections are ineligible rather than truncated.
    serde_json::to_writer(&mut remaining, &key).ok()?;
    let n = CAP - remaining.len();
    Some(bytes[..n].to_owned())
}

impl NumberAnchor {
    pub(super) fn capture(query: &str, context: &Value, generation: u64) -> Option<Self> {
        let questions = if request::number_question(query).is_some() {
            vec![query.trim().to_owned()]
        } else {
            request::followup(query)?;
            Vec::new() // Not an independent question: must link at delivery.
        };
        Some(Self {
            generation,
            board: board_key(context)?,
            questions,
        })
    }

    fn link(mut self, previous: Option<Self>, objective: &str) -> Option<Self> {
        if self.questions.is_empty() {
            let prev = previous?;
            if prev.generation.checked_add(1)? != self.generation
                || prev.board != self.board
                || prev.questions.len() >= WINDOW
            {
                return None;
            }
            self.questions = prev.questions;
            self.questions.push(objective.to_owned());
        }
        Some(self)
    }
}

pub(super) struct PreviousQuestions {
    generation: u64,
    reset: u64,
    pub(super) questions: Vec<String>,
}

impl PreviousQuestions {
    pub(super) fn read(
        session: &Mutex<ProviderSession>,
        epoch: u64,
        context: &Value,
    ) -> Option<Self> {
        let board = board_key(context)?;
        let s = session.lock().ok()?;
        let turn = s.dialogue_turns.back()?;
        let anchor = turn.number_anchor.as_ref()?;
        (turn.epoch == epoch
            && anchor.generation.checked_add(1)? == s.goal_generation
            && anchor.board == board)
            .then(|| Self {
                generation: s.goal_generation,
                reset: s.dialogue_reset,
                questions: anchor.questions.clone(),
            })
    }

    pub(super) fn still_current(&self, s: &ProviderSession) -> bool {
        s.state == "active"
            && s.goal_generation == self.generation
            && s.dialogue_reset == self.reset
            && s.dialogue_turns.back().is_some_and(|turn| {
                turn.number_anchor
                    .as_ref()
                    .is_some_and(|anchor| anchor.generation.checked_add(1) == Some(self.generation))
            })
    }
}

impl ProviderSession {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn commit_dialogue(
        &mut self,
        generation: u64,
        epoch: u64,
        reset: u64,
        objective: &str,
        goal_status: &str,
        reply: &str,
        number_anchor: Option<NumberAnchor>,
    ) {
        let reply = reply.trim();
        if self.state != "active"
            || epoch == 0
            || self.memory_epoch != epoch
            || self.goal_generation != generation
            || self.dialogue_reset != reset
            || reply.is_empty()
            || reply.starts_with('⚡')
        {
            return;
        }
        if self.dialogue_turns.len() == 6 {
            self.dialogue_turns.pop_front();
        }
        let previous = self
            .dialogue_turns
            .back_mut()
            .and_then(|turn| turn.number_anchor.take().filter(|_| turn.epoch == epoch));
        let number_anchor = number_anchor
            .filter(|_| goal_status == "completed")
            .and_then(|anchor| anchor.link(previous, objective));
        // Escape once, before checking the exact wire budget on recall.
        let prompt_json = json!({
            "objective": prompt_bounded_text(objective, 440),
            "goal_status": goal_status,
            "delivered_reply": prompt_bounded_text(reply, 420),
        })
        .to_string();
        self.dialogue_turns.push_back(DialogueTurn {
            epoch,
            number_anchor,
            prompt_json,
        });
    }

    pub(super) fn recall_dialogue(&self, epoch: u64) -> Option<String> {
        self.linked_dialogue(epoch, 0)
    }

    pub(super) fn linked_dialogue(&self, epoch: u64, required: usize) -> Option<String> {
        if epoch == 0 || self.memory_epoch != epoch {
            return None;
        }
        const PREFIX: &str = "{\"prior_dialogue\":[";
        let suffix = match required {
            0 | 1 => "]}",
            2 => "],\"linked_questions\":2}",
            3 => "],\"linked_questions\":3}",
            _ => return None,
        };
        let mut bytes = PREFIX.len() + suffix.len();
        let mut turns = [""; WINDOW];
        let mut count = 0;
        for turn in self
            .dialogue_turns
            .iter()
            .rev()
            .filter(|t| t.epoch == epoch)
            .take(WINDOW)
        {
            let size = turn.prompt_json.len() + usize::from(count > 0);
            if bytes + size > MAX_BYTES {
                break;
            }
            bytes += size;
            count += 1;
            turns[WINDOW - count] = &turn.prompt_json;
        }
        // Never focus using a field that the planner can no longer see.
        if count == 0 || count < required {
            return None;
        }
        let mut record = String::with_capacity(bytes);
        record.push_str(PREFIX);
        for (i, turn) in turns[WINDOW - count..].iter().enumerate() {
            if i > 0 {
                record.push(',');
            }
            record.push_str(turn);
        }
        record.push_str(suffix);
        Some(record)
    }
}
