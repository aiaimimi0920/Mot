//! One shared snapshot path for a local question and a resident observation.
use super::{verify, Agent, Offer};
use crate::{
    advice::{self, Decision},
    context::{DecisionBoard, Status},
    hub::Core,
    id,
    mood::Voice,
    Result,
};
use serde_json::{json, Value};
use std::time::Instant;

// Keep history separate from advice text: it is local to this player and
// must never be copied into a proactive chat, a queue or a model prompt.
fn local(mut response: Value, note: Option<String>) -> Value {
    if let Some(note) = note {
        response["observed_change"] = Value::String(note);
    }
    response
}

impl<C: Core> Agent<C> {
    pub(super) fn observation(&mut self, asking: bool) -> Result<Value> {
        let s = self.session.as_mut().ok_or("not_connected")?;
        let sid = Some(s.scope.session.as_str());
        let field = matches!(self.slot.as_str(), "trial" | "slot-field-trials");
        if asking && !field {
            return Err("unsupported_game");
        }
        let context = self.hub.call("context.pull", sid, json!({}))?;
        if self.slot == crate::workshop::SLOT {
            s.scope.validate_binding(&context)?;
            return crate::workshop::observe(&context);
        }
        let board = DecisionBoard::project(&s.scope, &context).inspect_err(|_| s.draft = None)?;
        let frame = &board.frame;
        if self.read_only {
            s.accept_frame(frame)?;
            let note = field
                .then(|| s.timing.note(&frame, &context["state_brief"]["trial"]))
                .flatten();
            if asking {
                return Ok(advice::answer(Decision::Silent, Voice::NotAuthorized));
            }
            s.observation_gap = false;
            let mut out = json!({"mode":"read_only","epoch":frame.epoch,"rev":frame.rev,"turn":frame.turn,"status":frame.status.as_str(),"suggestion":null,"companion":null,"chat_delivered":false});
            if let Some(note) = note {
                verify(&self.hub, &s.scope)?;
                out["local_note"] = json!(note);
            }
            return Ok(out);
        }
        // A pull can back off before returning. Do not use personal
        // facts on the strength of the lease from before that wait.
        let track_steps = board.player_step.is_some() && s.scope.chat;
        if self.memory_enabled || asking || track_steps {
            verify(&self.hub, &s.scope)?;
        }
        s.accept_frame(frame)?;
        Offer::reconcile(&mut s.draft, &board);
        let sid = Some(s.scope.session.as_str());
        let ns = &s.scope.namespace;
        let declined_turn = s
            .declined
            .filter(|(epoch, _)| *epoch == frame.epoch)
            .map(|(_, turn)| turn);
        // Let the player take their own next step without commentary.
        let resting = field && s.hint_pace.resting(frame.epoch, frame.turn);
        let give_space = resting
            || frame.status == Status::Playing
                && declined_turn.is_some_and(|turn| {
                    frame.turn == turn || turn.checked_add(1) == Some(frame.turn)
                });
        // Joining Field Trials on an already finished board is an
        // observation, not a witnessed outcome. A new process cannot
        // know whether another presence already acknowledged it.
        let terminal_baseline = field
            && matches!(frame.status, Status::Won | Status::Lost)
            && s.round
                .current()
                .is_none_or(|prior| prior.epoch != frame.epoch);
        let voice = if self.lost_grant
            || (!asking && (terminal_baseline || s.observation_gap))
            || !s.scope.chat
            || give_space
            || s.muted_epoch == Some(frame.epoch)
        {
            Voice::NotAuthorized
        } else {
            s.presence
                .for_frame(self.memory_enabled.then_some(&self.store), ns, asking)?
        };
        let eligible = !resting
            && declined_turn != Some(frame.turn)
            && s.pending.is_none()
            && s.attempted != Some((frame.epoch, frame.rev));
        let trial = board.trial();
        if asking {
            if !eligible || !s.scope.chat || self.lost_grant {
                return Ok(advice::answer(Decision::Silent, voice));
            }
            if !track_steps {
                let decision = advice::decide(&s.round, &board, &s.signal, None);
                return Ok(advice::answer(decision, voice));
            }
            // Same answer immediately after a click or after the next tick.
            // Asking cannot seed or increment the resident sample window.
            let view = s.signal.steps.ask_view(&board);
            let decision = advice::decide(&s.round, &board, &s.signal, view.risk());
            let (decision, note) = view.review(&board, decision);
            return Ok(local(advice::answer(decision, voice), note));
        }
        let win = !field
            && voice == Voice::Warm
            && self.memory_enabled
            && self.store.get(ns, "milestone")?.as_deref() == Some("shared_win");
        let prior = s
            .round
            .current()
            .filter(|_| !s.observation_gap)
            .map(|p| (p.epoch, p.status));
        let delta = match s.round.current() {
            Some(p) if p == frame => "unchanged",
            Some(p) if p.epoch == frame.epoch && p.status != frame.status => "status_changed",
            Some(p) if p.epoch == frame.epoch && p.turn.checked_add(1) == Some(frame.turn) => {
                "adjacent_turn"
            }
            Some(p) if p.epoch == frame.epoch => "public_refresh",
            _ => "first_frame",
        };
        let mut message =
            s.round
                .observe_ref(frame, Instant::now(), voice, win, self.model.as_deref())?;
        s.observation_gap = false;
        // The public coordinate is only a continuity fence, not hint input.
        let scene = crate::learning::scene_id(&context["state_brief"]["trial"]).filter(|_| field);
        let recovery = trial.and_then(|t| s.signal.repair.update(frame, t, scene));
        if let Some(t) = trial {
            s.signal.observe_board(&board, t);
        }
        if track_steps {
            s.signal.steps.observe(&board);
        } else {
            s.signal.steps = Default::default();
        }
        // First accepted frame after revocation is a silent baseline.
        // Do not retain any old player, frame, chat or ticket to do this.
        self.lost_grant = false;
        if self.memory_enabled {
            s.learning.update(prior, frame, scene)?;
        }
        let f_epoch = frame.epoch;
        let f_rev = frame.rev;
        let f_turn = frame.turn;
        let f_status = frame.status;
        let f_reason = frame.reason;
        let f_legal_empty = frame.legal.is_empty();
        let ((suggestion, hold), note) = if eligible {
            let decision = advice::decide(&s.round, &board, &s.signal, s.signal.steps.risk());
            let (decision, note) = s.signal.steps.review(&board, decision);
            (Offer::present(&mut s.draft, board, decision)?, note)
        } else {
            ((Value::Null, None), None)
        };
        if !message.is_null() && !win && suggestion["explanation"].is_string() {
            message["text"] = suggestion["explanation"].clone();
        }
        if let Some(line) = recovery.filter(|_| message["reason"] == "public_turn_advanced") {
            message["text"] = json!(line);
            message["reason"] = json!("visible_repair");
        }
        let delivery = if s.scope.chat && !message.is_null() {
            self.hub
                .call(
                    "chat.send",
                    sid,
                    json!({
                        "message_id":id()?, "audience":"player_only",
                        "provenance":"ai_companion", "text":message["text"]
                    }),
                )
                .and_then(|r| {
                    if r["delivered"] == true {
                        Ok(true)
                    } else {
                        Err("delivery_not_confirmed")
                    }
                })
        } else {
            Ok(false)
        };
        if let Err(
            e @ ("permission_denied"
            | "revoked"
            | "reply_mismatch"
            | "invalid_json"
            | "hub_rejected_or_unknown"
            | "oversize_reply"),
        ) = delivery
        {
            return Err(e);
        }
        let explanation = hold.as_deref().or_else(|| {
            f_reason
                .filter(|_| declined_turn != Some(f_turn))
                .and_then(crate::sokoban::explanation)
        });
        Ok(local(
            json!({
                "epoch":f_epoch, "rev":f_rev, "turn":f_turn, "delta":delta,
                "status":f_status.as_str(),
                "stop_reason":f_reason.filter(|_| f_legal_empty),
                "advice_explanation":explanation, "suggestion":suggestion, "companion":message,
                "chat_delivered":delivery == Ok(true), "chat_error":delivery.err()
            }),
            note,
        ))
    }
}
