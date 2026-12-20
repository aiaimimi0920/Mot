//! One local proposal, not a Hub approval. Owned by exactly one Session.
use super::{receipt, verify, Session};
use crate::{
    advice::{
        Decision, CALIBRATION_MEMORY, COMPASS_MEMORY, DETOUR, EXPOSURE_MEMORY, GOAL_RETRY,
        PHASE_MEMORY, PUBLIC_SIGNAL, RISK_DETOUR, RISK_RECHECK,
    },
    context::{argument, method, DecisionBoard},
    hub::Core,
    id,
    short_str::KeyStr,
    Result,
};
use serde_json::{json, Value};

pub(super) struct Offer {
    ticket: String,
    board: DecisionBoard,
    choice: KeyStr,
    reason: &'static str,
}

impl Offer {
    // An explanation of missing evidence is local only. It must retire an
    // outstanding draft and never become a card or a proactive message.
    pub fn present(
        slot: &mut Option<Self>,
        board: DecisionBoard,
        decision: Decision,
    ) -> Result<(Value, Option<String>)> {
        match decision {
            Decision::Suggest(a) => {
                let ticket = Self::issue(slot, board, &a.choice, a.reason)?.to_owned();
                let mut map = serde_json::Map::new();
                map.insert("ticket".into(), Value::String(ticket));
                map.insert("choice".into(), Value::String(a.choice));
                map.insert("reason".into(), Value::String(a.reason.into()));
                if let Some(hint) = a.explanation {
                    map.insert("explanation".into(), Value::String(hint));
                }
                Ok((Value::Object(map), None))
            }
            other => {
                *slot = None;
                let why = if let Decision::Hold(why) = other {
                    Some(why)
                } else {
                    None
                };
                Ok((Value::Null, why))
            }
        }
    }

    pub fn reconcile(slot: &mut Option<Self>, board: &DecisionBoard) {
        if slot.as_ref().is_some_and(|p| p.board != *board) {
            *slot = None;
        }
    }

    // Called after reconcile against the current board. Repeated polls of the
    // same proposal neither allocate a fresh snapshot nor rotate the ticket.
    fn issue<'a>(
        slot: &'a mut Option<Self>,
        board: DecisionBoard,
        choice: &str,
        reason: &'static str,
    ) -> Result<&'a str> {
        if slot
            .as_ref()
            .is_none_or(|old| old.choice.as_str() != choice || old.reason != reason)
        {
            *slot = Some(Self {
                ticket: id()?,
                board,
                choice: KeyStr::from_str(choice),
                reason,
            });
        }
        Ok(&slot.as_ref().expect("issued offer").ticket)
    }
}

impl Session {
    // Both actions consume one valid ticket. A wrong ticket never consumes
    // the player's current choice, but a failed recheck does.
    fn take_offer(&mut self, ticket: &str) -> Result<Offer> {
        let offer = self.draft.as_ref().ok_or("no_suggestion")?;
        if offer.ticket != ticket || self.pending.is_some() {
            return Err("invalid_confirmation");
        }
        Ok(self.draft.take().expect("checked active suggestion"))
    }

    pub(super) fn decline(&mut self, ticket: &str) -> Result<Value> {
        let frame = self.take_offer(ticket)?.board.frame;
        self.declined = Some((frame.epoch, frame.turn));
        self.hint_pace.decline(frame.epoch, frame.turn);
        Ok(json!({"declined":true}))
    }

    pub(super) fn confirm(&mut self, hub: &impl Core, slot: &str, ticket: &str) -> Result<Value> {
        let Offer {
            board,
            choice,
            reason,
            ..
        } = self.take_offer(ticket)?;
        let sid = Some(self.scope.session.as_str());
        let fresh =
            DecisionBoard::project(&self.scope, &hub.call("context.pull", sid, json!({}))?)?;
        if fresh != board {
            return Err("stale_context");
        }
        let choice_str = choice.as_str();
        let supported = match reason {
            DETOUR | GOAL_RETRY => self
                .signal
                .steps
                .supports_recovery(&fresh, choice_str, reason),
            RISK_DETOUR | RISK_RECHECK => {
                self.signal.steps.supports_risk(&fresh, choice_str, reason)
            }
            PHASE_MEMORY => self.signal.supports_phase(&fresh, choice_str),
            CALIBRATION_MEMORY => self.signal.supports_calibration(&fresh, choice_str),
            EXPOSURE_MEMORY => self.signal.supports_exposure(&fresh, choice_str),
            COMPASS_MEMORY => self.signal.supports_compass(&fresh, choice_str),
            PUBLIC_SIGNAL => self.signal.supports_signal(&fresh, choice_str),
            _ => true,
        };
        if !supported {
            return Err("stale_context");
        }
        let frame = board.frame;
        verify(hub, &self.scope)?;
        self.accept_frame(&frame)?;
        let sid = Some(self.scope.session.as_str());
        let q = json!({
            "queue_id":id()?, "epoch":frame.epoch, "based_on_rev":frame.rev,
            "trigger":"proactive", "supersedes":false,
            "intent_summary":"Player selected companion suggestion",
            "steps":[{"step_index":0, "method_id":method(slot)?, "actor":"player",
                "args":{(argument(slot)):choice_str}}]
        });
        self.attempted = Some((frame.epoch, frame.rev));
        self.pending = Some(q.clone());
        let reply = match hub.call("queue.submit", sid, q.clone()) {
            Err("confirmation_required") => {
                // Only the Hub's authenticated, matching event unlocks this exact queue.
                hub.confirmed(&self.scope.session, &q)?;
                verify(hub, &self.scope)?;
                hub.call("queue.submit", sid, q.clone())?
            }
            other => other?,
        };
        receipt(self, &q, &reply)
    }
}
