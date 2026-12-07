use crate::{
    context::{argument, method, DecisionBoard, Scope, Status},
    hub::Core,
    id,
    learning::Learning,
    memory::Memory,
    mood::{CompanionModel, Round, Voice},
    text, Result,
};
use serde_json::{json, Value};
use std::time::Instant;
mod offer;
use offer::Offer;

struct Session {
    scope: Scope,
    observation_gap: bool,
    timing: crate::public_timing::Timing,
    seen_epoch: Option<u64>,
    round: Round,
    signal: crate::advice::Signal,
    draft: Option<Offer>,
    pending: Option<Value>,
    attempted: Option<(u64, u64)>,
    declined: Option<(u64, u64)>, // epoch + public turn, not a transient grant revision
    learning: Learning,
    muted_epoch: Option<u64>,
    presence: crate::presence::Presence,
    hint_pace: crate::field_hint::Pace,
}
impl Session {
    fn mark_observation_gap(&mut self) {
        self.observation_gap = true;
        self.draft = None;
        self.signal = Default::default();
        // Keep the epoch/revision floor and any pending queue receipt.
    }
    // A verified player query can see the next game before the resident tick.
    // Retire old evidence without treating the query as a spoken observation.
    fn enter_epoch(&mut self, epoch: u64) -> Result<()> {
        if let Some(old) = self.seen_epoch {
            if epoch < old {
                return Err("stale_context");
            }
            if epoch == old {
                return Ok(());
            }
            self.round = Round::default();
            self.timing = Default::default();
            self.signal = Default::default();
            self.learning = Learning::default();
            self.draft = None;
            self.declined = None;
            self.hint_pace = Default::default();
            self.muted_epoch = None;
            // The grant, presence preference and outstanding receipt survive.
        }
        self.seen_epoch = Some(epoch);
        Ok(())
    }
}
pub struct Agent<C> {
    hub: C,
    slot: String,
    store: Memory,
    model: Option<Box<dyn CompanionModel>>,
    session: Option<Session>,
    search_limit: usize,
    read_only: bool,
    memory_enabled: bool,
    lost_grant: bool,
    last_tick: &'static str,
    ticks: u64,
    open_failed: bool,
}
impl<C: Core> Agent<C> {
    pub fn new(
        hub: C,
        slot: String,
        store: Memory,
        model: Option<Box<dyn CompanionModel>>,
    ) -> Self {
        let workshop = slot == crate::workshop::SLOT;
        Self {
            hub,
            slot,
            store,
            model,
            session: None,
            search_limit: crate::sokoban::LIMIT,
            read_only: workshop,
            memory_enabled: !workshop,
            lost_grant: false,
            last_tick: "idle",
            ticks: 0,
            open_failed: false,
        }
    }
    pub fn local_policy(mut self, read_only: bool, memory_enabled: bool) -> Self {
        self.read_only = read_only || self.slot == crate::workshop::SLOT;
        self.memory_enabled = memory_enabled;
        self
    }
    pub fn with_search_limit(mut self, limit: usize) -> Result<Self> {
        if !(1..=crate::sokoban::LIMIT).contains(&limit) {
            return Err("invalid_search_limit");
        }
        self.search_limit = limit;
        Ok(self)
    }
    pub fn command(&mut self, v: &Value) -> Result<Value> {
        let result = self.dispatch(v);
        if matches!(result, Err("outcome_unknown"))
            && matches!(v["op"].as_str(), Some("observe" | "ask_next"))
        {
            if let Some(s) = self.session.as_mut() {
                s.mark_observation_gap();
            }
        }
        if matches!(
            result,
            Err("permission_denied"
                | "revoked"
                | "context_mismatch"
                | "reply_mismatch"
                | "invalid_json"
                | "oversize_reply"
                | "hub_rejected_or_unknown")
        ) && self.session.is_some()
        {
            self.session = None;
            self.lost_grant = true;
        }
        result
    }
    fn dispatch(&mut self, v: &Value) -> Result<Value> {
        let op = text(v, "op")?;
        if op == "health" {
            let state = if self.session.is_none() {
                "needs_grant"
            } else {
                match self.heartbeat() {
                    Ok(()) => "authorized",
                    Err("revoked" | "permission_denied") => "needs_grant",
                    Err(_) => "unverified",
                }
            };
            let lifecycle = if method(&self.slot).is_err() {
                "unsupported"
            } else if self.lost_grant && self.session.is_none() {
                "grant_lost"
            } else if self.open_failed
                || state == "unverified"
                || (state == "authorized"
                    && (self.last_tick == "fault"
                        || self.session.as_ref().is_some_and(|s| s.observation_gap)))
            {
                "fault"
            } else if self.session.is_none() {
                "idle"
            } else {
                "active"
            };
            return Ok(
                json!({"process":"ready","session":state,"authorized":state=="authorized","lifecycle":lifecycle,
                "last_tick":self.last_tick,"tick_count":self.ticks,"reauthorize":"explicit_open"}),
            );
        }
        if op == "status" {
            return Ok(
                json!({"mode":if self.read_only {"read_only"} else {"confirm_only"},"slot":self.slot,"connected":self.session.is_some(),"memory":if self.memory_enabled {"explicit_consent"} else {"off"},"pending_queue":self.session.as_ref().is_some_and(|s|s.pending.is_some())}),
            );
        }
        if self.read_only
            && matches!(
                op,
                "confirm"
                    | "decline"
                    | "remember"
                    | "forget"
                    | "decide_learning"
                    | "mute_round"
                    | "presence"
            )
        {
            return Err("read_only");
        }
        if !self.memory_enabled
            && matches!(
                op,
                "remember"
                    | "memory"
                    | "forget"
                    | "review_learning"
                    | "decide_learning"
                    | "ask_retry"
            )
        {
            return Err("memory_disabled");
        }
        if op == "open" {
            if self.session.is_some() {
                return Err("already_connected");
            }
            // The Hub treats an empty method map as "all capabilities". Name
            // the slot's real method but request zero actors to grant no moves.
            let actors = if self.read_only {
                json!([])
            } else {
                json!(["player"])
            };
            let selector = method(&self.slot)?;
            self.open_failed = true;
            let r=self.hub.call("session.authorize",None,json!({"slot_id":self.slot,"requested_scope":{"allow_chat":!self.read_only,"permitted_methods":{(selector):actors}}}))?;
            let scope = Scope::authorized(&self.slot, &r).and_then(|s| {
                if self.read_only
                    && (s.chat
                        || ["allow_visual", "allow_audio"]
                            .iter()
                            .any(|k| r["frozen_scope"].get(k).is_some_and(|v| v != false))
                        || !r["frozen_scope"]["permitted_methods"]
                            .as_object()
                            .is_some_and(|m| m.is_empty()))
                {
                    Err("read_only_scope_mismatch")
                } else {
                    Ok(s)
                }
            });
            let mut scope = match scope {
                Ok(s) => s,
                Err(e) => {
                    if let Ok(s) = text(&r, "session_id") {
                        self.hub.call("session.close", Some(s), json!({}))?;
                    }
                    return Err(e);
                }
            };
            scope.search_limit = self.search_limit;
            verify(&self.hub, &scope)?;
            self.open_failed = false;
            self.last_tick = "idle";
            self.session = Some(Session {
                scope,
                observation_gap: false,
                timing: Default::default(),
                seen_epoch: None,
                round: Round::default(),
                signal: Default::default(),
                draft: None,
                pending: None,
                attempted: None,
                declined: None,
                learning: Learning::default(),
                muted_epoch: None,
                presence: Default::default(),
                hint_pace: Default::default(),
            });
            return Ok(json!({"connected":true}));
        }
        if matches!(
            op,
            "observe"
                | "confirm"
                | "receipt"
                | "decline"
                | "remember"
                | "forget"
                | "memory"
                | "review_learning"
                | "decide_learning"
                | "mute_round"
                | "ask_retry"
                | "ask_next"
                | "presence_status"
                | "presence_saved"
                | "presence"
        ) {
            // These commands otherwise never contact the Hub. A cached scope
            // must not expose personal preferences after the player revokes it.
            self.heartbeat()?;
        }
        let s = self.session.as_mut().ok_or("not_connected")?;
        let sid = Some(s.scope.session.as_str());
        let ns = &s.scope.namespace;
        match op {
            "presence" | "presence_status" | "presence_saved" => {
                if !s.scope.chat {
                    return Err("chat_not_granted");
                }
                if op == "presence_status" {
                    return s
                        .presence
                        .status(self.memory_enabled.then_some(&self.store), ns);
                }
                if op == "presence_saved" {
                    return Ok(
                        json!({"saved_mode":if self.memory_enabled{self.store.get(ns,"presence")?}else{None}}),
                    );
                }
                s.presence
                    .select(v, self.memory_enabled.then_some(&self.store), ns)
            }
            "observe" | "ask_next" => {
                let asking = op == "ask_next";
                let field = matches!(self.slot.as_str(), "trial" | "slot-field-trials");
                if asking && !field {
                    return Err("unsupported_game");
                }
                let context = self.hub.call("context.pull", sid, json!({}))?;
                if self.slot == crate::workshop::SLOT {
                    s.scope.validate_binding(&context)?;
                    return crate::workshop::observe(&context);
                }
                let board =
                    DecisionBoard::project(&s.scope, &context).inspect_err(|_| s.draft = None)?;
                let frame = &board.frame;
                if self.read_only {
                    s.enter_epoch(frame.epoch)?;
                    let note = field
                        .then(|| s.timing.note(&frame, &context["state_brief"]["trial"]))
                        .flatten();
                    if asking {
                        return Ok(crate::advice::answer(None, Voice::NotAuthorized));
                    }
                    s.observation_gap = false;
                    let mut out = json!({"mode":"read_only","epoch":frame.epoch,"rev":frame.rev,"turn":frame.turn,"status":format!("{:?}",frame.status),"suggestion":null,"companion":null,"chat_delivered":false});
                    if let Some(note) = note {
                        verify(&self.hub, &s.scope)?;
                        out["local_note"] = json!(note);
                    }
                    return Ok(out);
                }
                // A pull can back off before returning. Do not use personal
                // facts on the strength of the lease from before that wait.
                if self.memory_enabled || asking {
                    verify(&self.hub, &s.scope)?;
                }
                s.enter_epoch(frame.epoch)?;
                s.round.validate(frame)?;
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
                    let may_answer = eligible && s.scope.chat && !self.lost_grant;
                    if may_answer && board.unresolved_reservation() {
                        return Ok(
                            json!({"choice":null,"why":"题面要求提前预留，但当前读数不能确认准备是否完成。我先不推荐按哪个按钮。","reply":null}),
                        );
                    }
                    let a = may_answer
                        .then(|| crate::advice::decide(&s.round, &board, &s.signal))
                        .flatten();
                    return Ok(crate::advice::answer(a.as_ref(), voice));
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
                    Some(p) if p.epoch == frame.epoch && p.status != frame.status => {
                        "status_changed"
                    }
                    Some(p)
                        if p.epoch == frame.epoch && p.turn.checked_add(1) == Some(frame.turn) =>
                    {
                        "adjacent_turn"
                    }
                    Some(p) if p.epoch == frame.epoch => "public_refresh",
                    _ => "first_frame",
                };
                let mut message = s.round.observe(
                    frame.clone(),
                    Instant::now(),
                    voice,
                    win,
                    self.model.as_deref(),
                )?;
                s.observation_gap = false;
                let recovery = trial.and_then(|t| s.signal.repair.update(&frame, t));
                if let Some(t) = trial {
                    s.signal.observe(&frame, t);
                }
                // First accepted frame after revocation is a silent baseline.
                // Do not retain any old player, frame, chat or ticket to do this.
                self.lost_grant = false;
                if self.memory_enabled {
                    s.learning.update(
                        prior,
                        &frame,
                        crate::learning::scene_id(&context["state_brief"]["trial"])
                            .filter(|_| field),
                    )?;
                }
                let mut suggestion = Value::Null;
                if eligible {
                    if let Some(crate::advice::Advice {
                        choice,
                        reason,
                        explanation,
                    }) = crate::advice::decide(&s.round, &board, &s.signal)
                    {
                        let ticket = Offer::issue(&mut s.draft, &board, &choice)?;
                        suggestion = json!({"ticket":ticket,"choice":choice,"reason":reason});
                        if let Some(hint) = explanation {
                            if !message.is_null() && !win {
                                message["text"] = json!(&hint);
                            }
                            suggestion["explanation"] = json!(hint);
                        }
                    } else {
                        s.draft = None;
                    }
                }
                if let Some(line) = recovery.filter(|_| message["reason"] == "public_turn_advanced")
                {
                    message["text"] = json!(line);
                    message["reason"] = json!("visible_repair");
                }
                let delivery = if s.scope.chat && !message.is_null() {
                    self.hub.call("chat.send",sid,json!({"message_id":id()?,"audience":"player_only","provenance":"ai_companion","text":message["text"]})).and_then(|r|if r["delivered"]==true{Ok(true)}else{Err("delivery_not_confirmed")})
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
                Ok(
                    json!({"epoch":frame.epoch,"rev":frame.rev,"turn":frame.turn,"delta":delta,"status":format!("{:?}",frame.status),"stop_reason":frame.reason.filter(|_| frame.legal.is_empty()),"advice_explanation":frame.reason.filter(|_| declined_turn!=Some(frame.turn)).and_then(crate::sokoban::explanation),"suggestion":suggestion,"companion":message,"chat_delivered":delivery==Ok(true),"chat_error":delivery.err()}),
                )
            }
            "mute_round" => {
                s.muted_epoch = Some(s.round.current().ok_or("no_observation")?.epoch);
                Ok(json!({"muted":true}))
            }
            "review_learning" | "decide_learning" | "ask_retry" => {
                let context = self.hub.call("context.pull", sid, json!({}))?;
                let current = s.scope.project(&context)?;
                verify(&self.hub, &s.scope)?;
                s.enter_epoch(current.epoch)?;
                let ns = &s.scope.namespace;
                let scene = crate::learning::scene_id(&context["state_brief"]["trial"])
                    .filter(|_| matches!(self.slot.as_str(), "slot-field-trials" | "trial"));
                if op == "ask_retry" {
                    let mut reply = None;
                    if let Some(scene) = scene.filter(|_| {
                        !self.read_only
                            && s.scope.chat
                            && !self.lost_grant
                            && current.status == Status::Playing
                            && s.muted_epoch != Some(current.epoch)
                    }) {
                        if self.store.get(ns, "style")?.as_deref() != Some("quiet") {
                            reply = self.store.recalled(ns, scene, current.epoch)?;
                        }
                    }
                    return Ok(json!({"reply":reply}));
                }
                if op == "review_learning" {
                    return Ok(json!({"proposal":s.learning.view(&current,scene)}));
                }
                s.learning.decide(v, &current, scene, &self.store, ns)
            }
            "decline" => {
                let ticket = text(v, "ticket")?;
                let offer = s.draft.as_ref().ok_or("no_suggestion")?;
                if ticket != offer.ticket || s.pending.is_some() {
                    return Err("invalid_confirmation");
                }
                let frame = &offer.board.frame;
                s.declined = Some((frame.epoch, frame.turn));
                s.hint_pace.decline(frame.epoch, frame.turn);
                s.draft = None;
                Ok(json!({"declined":true}))
            }
            "confirm" => {
                let ticket = text(v, "ticket")?;
                let offer = s.draft.as_ref().ok_or("no_suggestion")?;
                if offer.ticket != ticket || s.pending.is_some() {
                    return Err("invalid_confirmation");
                }
                let Offer {
                    board: offered,
                    choice,
                    ..
                } = s.draft.take().expect("checked active suggestion");
                let fresh = DecisionBoard::project(
                    &s.scope,
                    &self.hub.call("context.pull", sid, json!({}))?,
                )?;
                if fresh != offered {
                    return Err("stale_context");
                }
                let frame = offered.frame;
                verify(&self.hub, &s.scope)?;
                let q = json!({"queue_id":id()?,"epoch":frame.epoch,"based_on_rev":frame.rev,"trigger":"proactive","supersedes":false,"intent_summary":"Player selected companion suggestion","steps":[{"step_index":0,"method_id":method(&self.slot)?,"actor":"player","args":{(argument(&self.slot)):choice}}]});
                s.attempted = Some((frame.epoch, frame.rev));
                s.pending = Some(q.clone());
                let reply = match self.hub.call("queue.submit", sid, q.clone()) {
                    Err("confirmation_required") => {
                        // Only the Hub's authenticated, matching event unlocks this exact queue.
                        self.hub.confirmed(&s.scope.session, &q)?;
                        verify(&self.hub, &s.scope)?;
                        self.hub.call("queue.submit", sid, q.clone())?
                    }
                    other => other?,
                };
                receipt(s, &q, &reply)
            }
            "receipt" => {
                let q = s.pending.clone().ok_or("no_pending_queue")?;
                let r = self
                    .hub
                    .call("queue.query", sid, json!({"queue_id":q["queue_id"]}))?;
                receipt(s, &q, &r)
            }
            "remember" => {
                let k = text(v, "key")?;
                if k == "presence" {
                    return Err("use_presence_control");
                }
                let val = text(v, "value")?;
                if k == "milestone"
                    && !s.round.current().is_some_and(|f| {
                        matches!(
                            (f.status, val),
                            (Status::Won, "shared_win") | (Status::Lost, "shared_retry")
                        )
                    })
                {
                    return Err("milestone_not_observed");
                }
                self.store.save(ns, k, val, v["consent"] == true)?;
                if k == "milestone" {
                    s.learning.clear();
                }
                Ok(json!({"saved":true}))
            }
            "memory" => Ok(
                json!({"style":self.store.get(ns,"style")?,"milestone":self.store.get(ns,"milestone")?}),
            ),
            "forget" => {
                let k = text(v, "key")?;
                if !matches!(k, "style" | "milestone" | "presence") {
                    return Err("invalid_fact");
                }
                self.store.forget(ns, k)?;
                if k == "presence" {
                    s.presence = Default::default();
                }
                if k == "milestone" {
                    s.learning.clear();
                }
                Ok(json!({"deleted":true}))
            }
            "close" => {
                self.hub.call("session.close", sid, json!({}))?;
                self.session = None;
                self.lost_grant = false;
                self.last_tick = "idle";
                Ok(json!({"closed":true}))
            }
            _ => Err("unsupported_command"),
        }
    }
    pub fn shutdown(&mut self) -> Result<Value> {
        if self.session.is_some() {
            match self.command(&json!({"op":"close"})) {
                Ok(_) | Err("revoked") => (),
                Err(e) => return Err(e),
            }
        }
        Ok(json!({"stopped":true}))
    }
    /// Periodic public observation may speak, but never calls queue.submit.
    fn heartbeat(&mut self) -> Result<()> {
        let scope = &self.session.as_ref().ok_or("not_connected")?.scope;
        match verify(&self.hub, scope) {
            Err("outcome_unknown") => {
                if let Some(s) = self.session.as_mut() {
                    s.mark_observation_gap();
                }
                Err("outcome_unknown")
            }
            Err(e @ ("revoked" | "permission_denied")) => {
                self.session = None;
                self.lost_grant = true;
                Err(e)
            }
            other => other.map(|_| ()),
        }
    }
    pub fn tick(&mut self) -> Result<()> {
        self.ticks = self.ticks.saturating_add(1);
        let r = self.observe_tick();
        self.last_tick = match r {
            Err("revoked" | "permission_denied") => "denied",
            Err(_) => "fault",
            Ok(()) if self.session.is_some() => "observed",
            Ok(()) => "idle",
        };
        r
    }
    fn observe_tick(&mut self) -> Result<()> {
        if self.session.is_some() {
            let v = self.command(&json!({"op":"observe"}))?;
            if !v["chat_error"].is_null() {
                return Err("chat_delivery_unconfirmed");
            }
        }
        Ok(())
    }
}
fn verify(hub: &impl Core, scope: &Scope) -> Result<()> {
    match hub.call("session.heartbeat", Some(&scope.session), json!({})) {
        Ok(v) => scope.verify_grant(&v),
        Err(e @ ("outcome_unknown" | "revoked")) => Err(e),
        Err(_) => Err("permission_denied"),
    }
}
fn receipt(s: &mut Session, q: &Value, r: &Value) -> Result<Value> {
    if q["queue_id"] != r["queue_id"] {
        return Err("receipt_mismatch");
    }
    let state = text(r, "queue_state")?;
    let steps = r["step_receipts"].as_array();
    if let Some(a) = steps {
        if a.len() > 1
            || a.iter().any(|v| {
                v["step_index"] != 0
                    || v["method_id"] != q["steps"][0]["method_id"]
                    || v["actor"] != "player"
                    || !matches!(
                        v["state"].as_str(),
                        Some(
                            "pending"
                                | "executing"
                                | "succeeded"
                                | "failed"
                                | "cancelled"
                                | "aborted"
                                | "unknown"
                        )
                    )
            })
        {
            return Err("receipt_mismatch");
        }
    } else if !r["step_receipts"].is_null() {
        return Err("invalid_receipt");
    }
    match state {
        "completed" if steps.is_some_and(|a| a.len() == 1 && a[0]["state"] == "succeeded") => {
            s.pending = None
        }
        "cancelled" | "failed" | "declined" | "rejected" | "expired" | "aborted" => {
            s.pending = None
        }
        "pending" | "accepted" | "running" | "executing" | "awaiting_confirmation" => {}
        _ => return Err("outcome_unknown"),
    }
    Ok(
        json!({"queue_id":q["queue_id"],"queue_state":state,"step_state":r["step_receipts"][0]["state"]}),
    )
}
