use crate::{
    context::{method, Frame, Scope, Status},
    hub::Core,
    learning::Learning,
    memory::Memory,
    mood::{CompanionModel, Round},
    text, Result,
};
use serde_json::{json, Value};
mod observation;
mod offer;
use offer::Offer;

struct Session {
    scope: Scope,
    observation_gap: bool,
    timing: crate::public_timing::Timing,
    seen_epoch: Option<u64>,
    context_floor: Option<(u64, u64)>, // accepted revision and turn for the current epoch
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
    // Ordered pulls share a high-water mark without becoming resident samples.
    fn accept_frame(&mut self, frame: &Frame) -> Result<()> {
        self.enter_epoch(frame.epoch)?;
        self.round.validate(frame)?;
        if self
            .context_floor
            .is_some_and(|(rev, turn)| frame.rev < rev || frame.turn < turn)
        {
            return Err("stale_context");
        }
        self.context_floor = Some((frame.rev, frame.turn));
        Ok(())
    }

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
            self.context_floor = None;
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
        if result.is_err() && matches!(v["op"].as_str(), Some("observe" | "ask_next")) {
            if let Some(s) = self.session.as_mut() {
                if matches!(result, Err("outcome_unknown")) {
                    s.mark_observation_gap();
                } else {
                    // A rejected or malformed frame cannot bridge two samples.
                    s.signal.steps = Default::default();
                }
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
                context_floor: None,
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
            "observe" | "ask_next" => self.observation(op == "ask_next"),
            "mute_round" => {
                s.muted_epoch = Some(s.round.current().ok_or("no_observation")?.epoch);
                Ok(json!({"muted":true}))
            }
            "review_learning" | "decide_learning" | "ask_retry" => {
                let context = self.hub.call("context.pull", sid, json!({}))?;
                let current = s.scope.project(&context)?;
                verify(&self.hub, &s.scope)?;
                s.accept_frame(&current)?;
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
            "decline" => s.decline(text(v, "ticket")?),
            "confirm" => s.confirm(&self.hub, &self.slot, text(v, "ticket")?),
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
