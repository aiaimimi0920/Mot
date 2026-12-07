//! Explicitly selected local demo partnership. Waiting/ticking never submits a queue.
use crate::{
    chest_wire::{self as wire, Session},
    hub::{Core, Hub},
    id, Result,
};
use serde_json::{json, Value};
use std::{
    sync::{
        mpsc::{self, Receiver, TryRecvError},
        Arc,
    },
    time::Instant,
};

struct Offer {
    binding: Value,
    base: Value,
    method: &'static str,
    since: Instant,
}
struct Pending {
    offer: Offer,
    queue: Value,
    approval: Receiver<Result<()>>,
}
pub struct Chest {
    hub: Arc<Hub>,
    sid: String,
    scope: String,
    caps: String,
    method: Option<&'static str>,
    arrival: Option<(Value, Value)>,
    offer: Option<Offer>,
    pending: Option<Pending>,
    halted: bool,
}
impl Chest {
    pub fn new(hub: Hub) -> Self {
        Self {
            hub: Arc::new(hub),
            sid: String::new(),
            scope: String::new(),
            caps: String::new(),
            method: None,
            arrival: None,
            offer: None,
            pending: None,
            halted: false,
        }
    }
    fn session(&self) -> Session<'_> {
        Session {
            hub: &self.hub,
            sid: &self.sid,
            scope: self.scope.clone(),
            caps: self.caps.clone(),
        }
    }
    fn halt(&mut self) {
        self.halted = true;
        self.method = None;
        self.offer = None;
        self.pending = None;
        self.arrival = None;
    }
    fn open(&mut self) -> Result<Value> {
        if !self.sid.is_empty() || self.halted {
            return Err("already_started");
        }
        let a=self.hub.call("session.authorize",None,json!({"slot_id":wire::SLOT,"requested_scope":{"allow_chat":true,"permitted_methods":wire::methods()}}))?;
        self.sid = a["session_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("missing_session")?
            .into();
        let result = wire::scope(&a, true).and_then(|(scope, caps)| {
            self.scope = scope;
            self.caps = caps;
            self.session().proof()
        });
        if let Err(e) = result {
            let _ = self.shutdown();
            return Err(e);
        }
        self.method = Some("#01");
        Ok(json!({"mode":"chest_partner"}))
    }
    pub fn shutdown(&mut self) -> Result<Value> {
        self.halt();
        if !self.sid.is_empty() {
            match self.session().call("session.close", json!({})) {
                Ok(_) | Err("revoked" | "permission_denied") => self.sid.clear(),
                Err(e) => return Err(e),
            }
        }
        Ok(json!({"stopped":true}))
    }
    pub fn tick(&mut self) -> Result<()> {
        if !self.halted && !self.sid.is_empty() {
            if let Err(e) = self.session().proof() {
                self.halt();
                return Err(e);
            }
        }
        Ok(())
    }
    pub fn command(&mut self, v: &Value) -> Result<Value> {
        match v["op"].as_str() {
            Some("open") => return self.open(),
            Some("cancel" | "close") => return self.shutdown(),
            Some("health") => {
                let ok = !self.sid.is_empty() && !self.halted && self.tick().is_ok();
                return Ok(json!({"authorized":ok,"mode":"chest_partner"}));
            }
            _ => (),
        }
        if self.halted || self.sid.is_empty() {
            return Err("not_connected");
        }
        let r = match v["op"].as_str() {
            Some("chest_offer") => self.make_offer(),
            Some("chest_confirm") => self.confirm(&v["binding"]),
            Some("chest_result") => self.finish(&v["binding"]),
            _ => return Err("unsupported_command"),
        };
        // A bad/replayed binding cannot consume somebody else's live offer.
        if let Err(e) = r {
            if !matches!(
                e,
                "wrong_binding" | "no_offer" | "no_pending" | "busy" | "finished"
            ) {
                self.halt()
            }
        }
        r
    }
    fn make_offer(&mut self) -> Result<Value> {
        if self.offer.is_some() || self.pending.is_some() {
            return Err("busy");
        }
        let method = self.method.ok_or("finished")?;
        let base = self.session().view()?;
        if self
            .arrival
            .as_ref()
            .is_some_and(|(e, r)| base["epoch"] != *e || base["rev"] != *r)
        {
            return Err("stale_context");
        }
        if !wire::ready(&base, method) {
            return Err("not_ready");
        }
        let binding = json!({"session":self.sid,"slot":wire::SLOT,"ticket":id()?,"method":method,"actor":"companion","target":"chest_R","epoch":base["epoch"],"rev":base["rev"]});
        self.offer = Some(Offer {
            binding: binding.clone(),
            base,
            method,
            since: Instant::now(),
        });
        Ok(binding)
    }
    fn confirm(&mut self, b: &Value) -> Result<Value> {
        if &self.offer.as_ref().ok_or("no_offer")?.binding != b {
            return Err("wrong_binding");
        }
        let o = self.offer.take().ok_or("no_offer")?;
        let s = self.session();
        s.fresh(&o.base, o.method, o.since)?;
        let q = s.queue(
            o.method,
            &o.base,
            b["ticket"].as_str().ok_or("wrong_binding")?,
        );
        match s.call("queue.submit", q.clone()) {
            // Hub policy may already allow this particular player-approved action.
            Ok(r) => self.feedback(o, r),
            Err("confirmation_required") => {
                let (tx, rx) = mpsc::channel();
                let (h, sid, copy) = (self.hub.clone(), self.sid.clone(), q.clone());
                // This worker can only observe. Cancellation drops its receiver.
                std::thread::spawn(move || {
                    let _ = tx.send(h.confirmed(&sid, &copy));
                });
                self.pending = Some(Pending {
                    offer: o,
                    queue: q,
                    approval: rx,
                });
                Ok(json!({"awaiting_player":true}))
            }
            Err(e) => Err(e),
        }
    }
    fn finish(&mut self, b: &Value) -> Result<Value> {
        let p = self.pending.as_ref().ok_or("no_pending")?;
        if &p.offer.binding != b {
            return Err("wrong_binding");
        }
        if p.offer.since.elapsed() >= wire::TTL {
            return Err("expired");
        }
        match p.approval.try_recv() {
            Ok(r) => r?,
            Err(TryRecvError::Empty) => return Ok(json!({"awaiting_player":true})),
            Err(_) => return Err("confirmation_unavailable"),
        }
        let p = self.pending.take().ok_or("no_pending")?;
        let s = self.session();
        s.fresh(&p.offer.base, p.offer.method, p.offer.since)?;
        let r = s.call("queue.submit", p.queue)?;
        self.feedback(p.offer, r)
    }
    fn feedback(&mut self, o: Offer, r: Value) -> Result<Value> {
        let s = self.session();
        let (v, receipt) = s.result(
            o.method,
            &o.base,
            o.binding["ticket"].as_str().ok_or("wrong_binding")?,
            r,
        )?;
        let text = if o.method == "#01" {
            "我到箱旁了，先等你决定开不开。"
        } else {
            "箱子打开了。"
        };
        let chat=s.call("chat.send",json!({"message_id":id()?,"audience":"player_only","provenance":"ai_companion","text":text}));
        let delivered = chat.is_ok_and(|r| r["delivered"] == true);
        self.method = if delivered && o.method == "#01" {
            Some("#02")
        } else {
            None
        };
        self.arrival = Some((v["epoch"].clone(), v["rev"].clone()));
        Ok(
            json!({"receipt":receipt,"queue_id":o.binding["ticket"],"epoch":v["epoch"],"rev":v["rev"],"chat_delivered":delivered}),
        )
    }
}
