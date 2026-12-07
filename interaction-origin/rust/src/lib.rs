//! Zero-dependency Rust Interaction Origin SDK for G2A V0.0.1.
//! Compatible with Bevy, Fyrox, Tauri, and custom Rust game hosts.

#![forbid(unsafe_code)]

pub mod jcs;
mod jcs_number;
#[cfg(test)]
mod jcs_vectors;
mod model;
pub mod sha256;
pub mod transport;
pub use model::*;
mod schema;
pub use schema::{validate_args_against_schema, SchemaBuilder};
mod state_view;
use state_view::*;
mod execution;
#[cfg(test)]
mod regression_tests;
#[cfg(test)]
mod resync_tests;
mod sync;
pub use execution::OriginExecuteError;

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use jcs::{canonicalize_utf8, digest_sha256, JsonArray, JsonObject, JsonValue};

pub const G2A_WIRE_VERSION: &str = "0.0.1";
pub const MAX_CANDIDATE_TARGETS: usize = 24;
pub const MAX_EXECUTION_LEDGER: usize = 512;

#[derive(Clone)]
pub struct StepExecutionToken {
    sdk: std::sync::Arc<OriginSdk>,
    execution_id: String,
}

impl StepExecutionToken {
    pub fn execution_id(&self) -> &str {
        &self.execution_id
    }

    pub fn is_in_flight(&self) -> bool {
        self.sdk.is_step_in_flight(&self.execution_id)
    }

    pub fn complete_succeeded(&self, summary: Option<JsonObject>) {
        self.sdk
            .complete_step(&self.execution_id, true, summary, None);
    }

    pub fn complete_failed(&self, reason: impl Into<String>) {
        self.sdk
            .complete_step(&self.execution_id, false, None, Some(reason.into()));
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Pose3D {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw_deg: f64,
}

impl Pose3D {
    pub fn distance_to(&self, other: &Pose3D) -> f64 {
        let dx = other.x - self.x;
        let dy = other.y - self.y;
        let dz = other.z - self.z;
        (dx * dx + dy * dy + dz * dz).sqrt()
    }

    /// Computes a 360-degree yaw-relative deictic anchor (e.g. "ahead 2.4m", "front-right 4.0m", "pointed_ray").
    pub fn format_player_deictic_anchor(&self, target: &Pose3D, is_pointed: bool) -> String {
        let dist = self.distance_to(target);
        if is_pointed {
            return format!("pointed_ray {dist:.1}m");
        }
        let dx = target.x - self.x;
        let dz = target.z - self.z;
        if (dx * dx + dz * dz) < 1e-6 {
            return format!("here {dist:.1}m");
        }
        let world_deg = dx.atan2(dz).to_degrees();
        let mut rel = (world_deg - self.yaw_deg) % 360.0;
        if rel > 180.0 {
            rel -= 360.0;
        } else if rel <= -180.0 {
            rel += 360.0;
        }
        let sector = if (-22.5..=22.5).contains(&rel) {
            "ahead"
        } else if (22.5..=67.5).contains(&rel) {
            "front-right"
        } else if (67.5..=112.5).contains(&rel) {
            "right"
        } else if (112.5..=157.5).contains(&rel) {
            "back-right"
        } else if (-67.5..-22.5).contains(&rel) {
            "front-left"
        } else if (-112.5..-67.5).contains(&rel) {
            "left"
        } else if (-157.5..-112.5).contains(&rel) {
            "back-left"
        } else {
            "behind"
        };
        format!("{sector} {dist:.1}m")
    }
}

pub type TransportFn = Box<dyn Fn(&str, &JsonValue) + Send + Sync + 'static>;
pub type FallibleTransportFn =
    Box<dyn Fn(&str, &JsonValue) -> Result<(), String> + Send + Sync + 'static>;
pub type DomainEffectHandler =
    Box<dyn Fn(&str, &JsonObject, &str) -> EffectOutcome + Send + Sync + 'static>;

struct RegCap {
    def: CapabilityEntry,
    handler: Arc<dyn Fn(&str, &JsonObject, &str) -> EffectOutcome + Send + Sync + 'static>,
}

#[derive(Clone)]
struct StateModule {
    snapshot_fn: Arc<dyn Fn() -> JsonObject + Send + Sync + 'static>,
    grants_fn: Arc<dyn Fn() -> Vec<ActiveMethodGrant> + Send + Sync + 'static>,
}

struct InnerState {
    current_epoch: i64,
    current_rev: i64,
    sync_enabled: bool,
    capabilities: BTreeMap<String, RegCap>,
    actors: BTreeMap<String, bool>,
    modules: BTreeMap<String, StateModule>,
    extensions_data: BTreeMap<String, JsonObject>,
    in_flight: BTreeMap<String, Box<dyn FnOnce() + Send + 'static>>,
    ledger: BTreeMap<String, OriginExecuteReply>,
    execution_fingerprints: BTreeMap<String, String>,
    ledger_order: VecDeque<String>,
    pending_settled: Vec<OriginExecuteReply>,
    last_sent_methods: BTreeMap<(String, String), String>,
    last_brief_digest: String,
    last_cap_payload: Option<JsonValue>,
    sync_needed: sync::Needed,
    last_sync_error: Option<String>,
    visual_ref: Option<JsonObject>,
    audio_ref: Option<JsonObject>,
    allowed_timeline_tags: Option<Vec<String>>,
    metrics: OriginMetrics,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OriginMetrics {
    pub frames_synced: u64,
    pub frames_rejected: u64,
    pub zero_change_skips: u64,
    pub steps_executed: u64,
    pub steps_settled_batch: u64,
    pub steps_cancelled: u64,
}

pub struct OriginSdk {
    slot_id: String,
    role_kind: String,
    billing_mode: String,
    room_id: String,
    faction_id: String,
    transport: FallibleTransportFn,
    chat_handler: Option<Box<dyn Fn(&str, &str) + Send + Sync + 'static>>,
    state: Mutex<InnerState>,
    sync_gate: Mutex<()>,
}

impl OriginSdk {
    pub fn new(
        slot_id: impl Into<String>,
        role_kind: impl Into<String>,
        billing_mode: impl Into<String>,
        room_id: impl Into<String>,
        faction_id: impl Into<String>,
        transport: TransportFn,
    ) -> Self {
        Self::new_fallible(
            slot_id,
            role_kind,
            billing_mode,
            room_id,
            faction_id,
            Box::new(move |op, payload| {
                transport(op, payload);
                Ok(())
            }),
        )
    }

    pub fn new_fallible(
        slot_id: impl Into<String>,
        role_kind: impl Into<String>,
        billing_mode: impl Into<String>,
        room_id: impl Into<String>,
        faction_id: impl Into<String>,
        transport: FallibleTransportFn,
    ) -> Self {
        Self {
            slot_id: slot_id.into(),
            role_kind: role_kind.into(),
            billing_mode: billing_mode.into(),
            room_id: room_id.into(),
            faction_id: faction_id.into(),
            transport,
            chat_handler: None,
            sync_gate: Mutex::new(()),
            state: Mutex::new(InnerState {
                current_epoch: 1,
                current_rev: 0,
                sync_enabled: true,
                capabilities: BTreeMap::new(),
                actors: BTreeMap::new(),
                modules: BTreeMap::new(),
                extensions_data: BTreeMap::new(),
                in_flight: BTreeMap::new(),
                ledger: BTreeMap::new(),
                execution_fingerprints: BTreeMap::new(),
                ledger_order: VecDeque::new(),
                pending_settled: Vec::new(),
                last_sent_methods: BTreeMap::new(),
                last_brief_digest: String::new(),
                last_cap_payload: None,
                sync_needed: sync::Needed::Delta,
                last_sync_error: None,
                visual_ref: None,
                audio_ref: None,
                allowed_timeline_tags: None,
                metrics: OriginMetrics::default(),
            }),
        }
    }

    pub fn with_chat_handler(
        mut self,
        handler: impl Fn(&str, &str) + Send + Sync + 'static,
    ) -> Self {
        self.chat_handler = Some(Box::new(handler));
        self
    }

    pub fn register_capability(&self, mut def: CapabilityEntry, handler: DomainEffectHandler) {
        if self.role_kind == "independent_npc" {
            def.permitted_actors.retain(|a| a != "player");
        }
        let mut st = self.state.lock().unwrap();
        st.capabilities.insert(
            def.method_id.clone(),
            RegCap {
                def,
                handler: Arc::from(handler),
            },
        );
    }

    pub fn get_capability_actors(&self, method_id: &str) -> Option<Vec<String>> {
        let st = self.state.lock().unwrap();
        st.capabilities
            .get(method_id)
            .map(|r| r.def.permitted_actors.clone())
    }

    pub fn current_rev(&self) -> i64 {
        self.state.lock().unwrap().current_rev
    }

    pub fn current_epoch(&self) -> i64 {
        self.state.lock().unwrap().current_epoch
    }

    pub fn is_step_in_flight(&self, execution_id: &str) -> bool {
        self.state
            .lock()
            .unwrap()
            .in_flight
            .contains_key(execution_id)
    }

    pub fn step_token(
        self: &std::sync::Arc<Self>,
        execution_id: impl Into<String>,
    ) -> StepExecutionToken {
        StepExecutionToken {
            sdk: std::sync::Arc::clone(self),
            execution_id: execution_id.into(),
        }
    }

    pub fn bind_actor_subject(&self, actor: &str) {
        let mut st = self.state.lock().unwrap();
        st.actors.insert(actor.to_owned(), true);
    }

    pub fn bind_state_module(
        &self,
        name: &str,
        snapshot_fn: impl Fn() -> JsonObject + Send + Sync + 'static,
        grants_fn: impl Fn() -> Vec<ActiveMethodGrant> + Send + Sync + 'static,
    ) {
        let mut st = self.state.lock().unwrap();
        st.modules.insert(
            name.to_owned(),
            StateModule {
                snapshot_fn: Arc::new(snapshot_fn),
                grants_fn: Arc::new(grants_fn),
            },
        );
    }

    pub fn attach_extension_data(
        &self,
        extension_name: &str,
        data: JsonObject,
        flush: bool,
    ) -> Result<(), String> {
        {
            let mut st = self.state.lock().unwrap();
            st.extensions_data.insert(extension_name.to_owned(), data);
        }
        if flush {
            self.flush_dirty_sync(false)?;
        }
        Ok(())
    }

    pub fn attach_visual_frame(&self, visual_ref: JsonObject, flush: bool) -> Result<(), String> {
        {
            let mut st = self.state.lock().unwrap();
            st.visual_ref = Some(visual_ref);
        }
        if flush {
            self.flush_dirty_sync(false)?;
        }
        Ok(())
    }

    pub fn attach_audio_segment(&self, audio_ref: JsonObject, flush: bool) -> Result<(), String> {
        {
            let mut st = self.state.lock().unwrap();
            st.audio_ref = Some(audio_ref);
        }
        if flush {
            self.flush_dirty_sync(false)?;
        }
        Ok(())
    }

    pub fn set_allowed_timeline_tags(&self, tags: Vec<String>, flush: bool) -> Result<(), String> {
        {
            let mut st = self.state.lock().unwrap();
            st.allowed_timeline_tags = Some(tags);
        }
        if flush {
            self.flush_dirty_sync(true)?;
        }
        Ok(())
    }

    pub fn metrics(&self) -> OriginMetrics {
        self.state.lock().unwrap().metrics
    }

    pub fn publish_capabilities_and_baseline(
        &self,
        opts: SlotPublishOptions,
    ) -> Result<(), String> {
        let _gate = self
            .sync_gate
            .try_lock()
            .map_err(|_| "sync_busy".to_owned())?;
        let cap_payload = {
            let st = self.state.lock().unwrap();
            let defs: JsonArray = st.capabilities.values().map(|r| r.def.to_json()).collect();
            let cap_digest = digest_sha256("g2a.cap.v1", &JsonValue::Array(defs.clone()))?;
            let mut o = JsonObject::new();
            o.insert("slot_id".to_owned(), JsonValue::from(self.slot_id.as_str()));
            o.insert(
                "role_kind".to_owned(),
                JsonValue::from(self.role_kind.as_str()),
            );
            o.insert(
                "billing_mode".to_owned(),
                JsonValue::from(self.billing_mode.as_str()),
            );
            o.insert(
                "origin_execute_url".to_owned(),
                JsonValue::from(opts.origin_execute_url.as_str()),
            );
            o.insert(
                "capability_table_digest".to_owned(),
                JsonValue::from(cap_digest),
            );
            o.insert("capabilities".to_owned(), JsonValue::Array(defs));
            if opts.disabled {
                o.insert("disabled".to_owned(), JsonValue::from(true));
            }
            if opts.max_sessions > 0 {
                o.insert(
                    "max_sessions".to_owned(),
                    JsonValue::from(opts.max_sessions),
                );
            }
            if opts.shared_cooldown_ms > 0 {
                o.insert(
                    "shared_cooldown_ms".to_owned(),
                    JsonValue::from(opts.shared_cooldown_ms),
                );
            }
            if !opts.allowlisted_cores.is_empty() {
                o.insert(
                    "allowlisted_cores".to_owned(),
                    JsonValue::Array(
                        opts.allowlisted_cores
                            .iter()
                            .map(|c| JsonValue::from(c.as_str()))
                            .collect(),
                    ),
                );
            }
            if !opts.allowlist_criteria_url.is_empty() {
                o.insert(
                    "allowlist_criteria_url".to_owned(),
                    JsonValue::from(opts.allowlist_criteria_url.as_str()),
                );
            }
            if !self.room_id.is_empty() {
                o.insert("room_id".to_owned(), JsonValue::from(self.room_id.as_str()));
            }
            if !self.faction_id.is_empty() {
                o.insert(
                    "faction_id".to_owned(),
                    JsonValue::from(self.faction_id.as_str()),
                );
            }
            let payload = JsonValue::Object(o);
            payload
        };
        {
            let mut st = self.state.lock().unwrap();
            st.last_cap_payload = Some(cap_payload);
            st.sync_needed = sync::Needed::Register;
        }
        self.flush_sync_locked(true, true).map(|_| ())
    }

    pub fn flush_dirty_sync(&self, significant_event: bool) -> Result<bool, String> {
        let _gate = self
            .sync_gate
            .try_lock()
            .map_err(|_| "sync_busy".to_owned())?;
        let result = self.flush_sync_locked(false, significant_event);
        self.state.lock().unwrap().last_sync_error = result.as_ref().err().cloned();
        result
    }

    pub fn flush_full_sync(&self) -> Result<(), String> {
        let _gate = self
            .sync_gate
            .try_lock()
            .map_err(|_| "sync_busy".to_owned())?;
        let result = self.flush_sync_locked(true, true).map(|_| ());
        self.state.lock().unwrap().last_sync_error = result.as_ref().err().cloned();
        result
    }

    pub fn last_sync_error(&self) -> Option<String> {
        self.state.lock().unwrap().last_sync_error.clone()
    }

    pub fn complete_step(
        &self,
        execution_id: &str,
        succeeded: bool,
        summary: Option<JsonObject>,
        reason: Option<String>,
    ) {
        let _ = self.complete_steps_batch(&[(execution_id.to_owned(), succeeded, summary, reason)]);
    }

    /// Atomically settles multiple sustained steps in one lock scope and emits at most one `origin.sync` delta frame.
    pub fn complete_steps_batch(
        &self,
        settlements: &[(String, bool, Option<JsonObject>, Option<String>)],
    ) -> usize {
        let count = {
            let mut st = self.state.lock().unwrap();
            let mut n = 0usize;
            for (execution_id, succeeded, summary, reason) in settlements {
                if st.in_flight.remove(execution_id).is_none() {
                    continue;
                }
                let rep = OriginExecuteReply {
                    execution_id: execution_id.clone(),
                    state: if *succeeded {
                        "succeeded".to_owned()
                    } else {
                        "failed".to_owned()
                    },
                    effect_summary: if *succeeded { summary.clone() } else { None },
                    failure_reason: if *succeeded { None } else { reason.clone() },
                };
                store_ledger_reply(&mut st, rep.clone());
                st.pending_settled.push(rep);
                n += 1;
            }
            st.metrics.steps_settled_batch += n as u64;
            n
        };
        if count > 0 {
            let _ = self.flush_dirty_sync(false);
        }
        count
    }

    pub fn cancel_in_flight_step(&self, execution_id: &str) -> OriginExecuteReply {
        self.cancel_in_flight_step_at_epoch(execution_id, None)
            .expect("Cancellation without epoch cannot reject the epoch")
    }

    fn cancel_in_flight_step_at_epoch(
        &self,
        execution_id: &str,
        epoch: Option<i64>,
    ) -> Result<OriginExecuteReply, OriginExecuteError> {
        let (cancel_cb, rep, should_sync) = {
            let mut st = self.state.lock().unwrap();
            if epoch.is_some_and(|epoch| epoch != st.current_epoch) {
                return Err(OriginExecuteError {
                    code: "stale_context",
                    http_status: 409,
                    message: "Epoch mismatch".into(),
                });
            }
            if let Some(cb) = st.in_flight.remove(execution_id) {
                let r = OriginExecuteReply {
                    execution_id: execution_id.to_owned(),
                    state: "cancelled".to_owned(),
                    effect_summary: None,
                    failure_reason: Some("cancelled_by_hub".to_owned()),
                };
                store_ledger_reply(&mut st, r.clone());
                st.pending_settled.push(r.clone());
                st.metrics.steps_cancelled += 1;
                (Some(cb), r, true)
            } else if let Some(prev) = st.ledger.get(execution_id) {
                (None, prev.clone(), false)
            } else {
                let reply = OriginExecuteReply {
                    execution_id: execution_id.to_owned(),
                    state: "cancelled".to_owned(),
                    effect_summary: None,
                    failure_reason: None,
                };
                store_ledger_reply(&mut st, reply.clone());
                (None, reply, false)
            }
        };
        if let Some(cb) = cancel_cb {
            cb();
        }
        if should_sync {
            let _ = self.flush_dirty_sync(false);
        }
        Ok(rep)
    }

    pub fn advance_epoch(&self) -> Result<(), String> {
        let _gate = self
            .sync_gate
            .try_lock()
            .map_err(|_| "sync_busy".to_owned())?;
        let callbacks = {
            let mut st = self.state.lock().unwrap();
            st.current_epoch = st.current_epoch.checked_add(1).ok_or("epoch_overflow")?;
            st.current_rev = 0;
            if st.sync_needed != sync::Needed::Register {
                st.sync_needed = sync::Needed::Full;
            }
            st.last_sent_methods.clear();
            drain_all_in_flight(&mut st, "epoch_advanced")
        };
        for cb in callbacks {
            cb();
        }
        self.flush_sync_locked(true, true).map(|_| ())
    }

    pub fn report_player_command(&self, text: &str) -> Result<(), String> {
        self.flush_dirty_sync(true)?;
        let mut o = JsonObject::new();
        o.insert("slot_id".to_owned(), JsonValue::from(self.slot_id.as_str()));
        o.insert("kind".to_owned(), JsonValue::from("player_command"));
        o.insert("text".to_owned(), JsonValue::from(text));
        (self.transport)("origin.player_event", &JsonValue::Object(o))
    }

    pub fn report_player_presence(
        &self,
        online: bool,
        remaining_online_humans: i64,
    ) -> Result<(), String> {
        {
            let mut st = self.state.lock().unwrap();
            st.sync_enabled = online || remaining_online_humans > 0;
        }
        let mut o = JsonObject::new();
        o.insert("slot_id".to_owned(), JsonValue::from(self.slot_id.as_str()));
        o.insert("kind".to_owned(), JsonValue::from("presence_changed"));
        o.insert("online".to_owned(), JsonValue::from(online));
        o.insert(
            "remaining_online_humans".to_owned(),
            JsonValue::from(remaining_online_humans),
        );
        (self.transport)("origin.player_event", &JsonValue::Object(o))
    }

    pub fn report_emergency_stop(&self) -> Result<(), String> {
        let callbacks = {
            let mut st = self.state.lock().unwrap();
            drain_all_in_flight(&mut st, "player_emergency_stop")
        };
        for cb in callbacks {
            cb();
        }
        let sync_result = self.flush_dirty_sync(false);
        let mut o = JsonObject::new();
        o.insert("slot_id".to_owned(), JsonValue::from(self.slot_id.as_str()));
        o.insert("kind".to_owned(), JsonValue::from("emergency_stop"));
        (self.transport)("origin.player_event", &JsonValue::Object(o))?;
        sync_result.map(|_| ())
    }

    pub fn report_queue_approval(
        &self,
        session_id: &str,
        queue_id: &str,
        queue_digest: &str,
        fingerprint: &str,
        approved: bool,
    ) -> Result<(), String> {
        let mut o = JsonObject::new();
        o.insert("slot_id".to_owned(), JsonValue::from(self.slot_id.as_str()));
        o.insert("kind".to_owned(), JsonValue::from("queue_approval"));
        o.insert("session_id".to_owned(), JsonValue::from(session_id));
        o.insert("queue_id".to_owned(), JsonValue::from(queue_id));
        o.insert("queue_digest".to_owned(), JsonValue::from(queue_digest));
        o.insert("fingerprint".to_owned(), JsonValue::from(fingerprint));
        o.insert("approved".to_owned(), JsonValue::from(approved));
        (self.transport)("origin.player_event", &JsonValue::Object(o))
    }

    pub fn report_npc_host_handoff(&self, new_player_id: &str) -> Result<(), String> {
        let cleaned = new_player_id.trim();
        if cleaned.is_empty() {
            return Err("new_player_id is required".to_owned());
        }
        if self.role_kind != "independent_npc" || self.billing_mode != "player_metered" {
            return Err("host_handoff requires player_metered independent_npc slot".to_owned());
        }
        let callbacks = {
            let mut st = self.state.lock().unwrap();
            st.sync_enabled = true;
            drain_all_in_flight(&mut st, "npc_host_handoff")
        };
        for cb in callbacks {
            cb();
        }
        self.flush_dirty_sync(false)?;
        let mut o = JsonObject::new();
        o.insert("slot_id".to_owned(), JsonValue::from(self.slot_id.as_str()));
        o.insert("kind".to_owned(), JsonValue::from("host_handoff"));
        o.insert("new_player_id".to_owned(), JsonValue::from(cleaned));
        (self.transport)("origin.player_event", &JsonValue::Object(o))
    }
}

#[cfg(test)]
mod tests;
