use crate::id;
use crate::provider::llm::{
    plan_turn, plan_turn_live, sanitize_and_validate_steps, validate_followup_steps,
    verify_ai_connectivity, warm_up_ai_endpoint_async, ActiveGoalPromptView, AiEndpointConfig,
    EndpointNegotiation, StreamPlanEvent, ThinkingTempo,
};
use crate::provider::memory_remote::MemoryRemote;
use crate::provider::store::{ProviderStore, MEMORY_HISTORY_LIMIT};
use crate::provider::transport::{CoreEndpoint, RelayBridge};
use crate::provider::{
    now_ms, ActivityRecord, MemorySearchConfig, OpeningHandoff, PlanOutput, ProviderConfig,
    UsageMetrics,
};
use g2a_origin::jcs;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

mod goal_flow;
mod memory_capture;
mod memory_entity_rank;
mod memory_graph;
#[cfg(test)]
mod memory_hybrid_tests;
mod memory_input;
mod memory_rank;
mod memory_recall;
mod memory_refresh;
use memory_capture::{record_entity_refresh, record_passive_epistemic_delta};
use memory_recall::Ranking as MemoryRanking;
mod query;
mod reaction;
#[cfg(test)]
mod reaction_coalescing_tests;
#[cfg(test)]
mod reaction_confirmation_tests;
mod reaction_evidence;
mod reaction_grants;
#[cfg(test)]
mod reaction_tests;
use goal_flow::{
    has_complete_receipts, interrupt_goal, round_needs_post_verify, soft_blocked, ChatDeliveries,
    ConfirmationFlightGuard, EvidenceSignature, GoalFence, GoalProgress,
};
use query::{QueryBudget, QueryRound};

const MAX_GOAL_ROUNDS: usize = 32;
const MAX_GOAL_TOTAL_ACTIONS: usize = 160;
const MAX_PLAN_STEPS_PER_ROUND: usize = 32;
const SETTINGS_KEY_AI_CONFIG: &str = "ai_endpoint_config";

pub struct ProviderSession {
    pub provider_session_id: String,
    pub g2a_session_id: String,
    pub tenant_id: String,
    pub player_id: String,
    pub game_instance_id: String,
    pub slot_id: String,
    pub namespace: String,
    pub scope_digest: String,
    pub frozen_scope: Value,
    pub capabilities: Vec<Value>,
    pub endpoint: CoreEndpoint,
    pub planner_mode: String,
    pub ai_override: Option<AiEndpointConfig>,
    pub auto_submit: bool,
    pub auto_react_events: bool,
    reaction: reaction::ReactionState,
    pub state: String, // "active" | "suspended" | "closed"
    latest_context: Option<ResidentContext>,
    pub context_evicted: bool,
    pub last_known_epoch: u64,
    pub last_known_rev: u64,
    pub active_goals_in_flight: usize,
    pub last_active_ms: u64,
    pub last_reacted_key: Option<String>,
    pub goal_generation: u64,
    pub active_goal_objective: Option<String>,
    pub active_goal_round: usize,
    active_goal_queue_id: Option<String>,
    confirmation_queue_id: Option<String>,
    pub pending_confirmation_queue: Option<Value>,
    pub memory_epoch: u64,
    pub epoch_observations: VecDeque<Value>,
    epoch_refreshes: VecDeque<Value>,
    epoch_observation_count: u64,
    dialogue_turns: VecDeque<DialogueTurn>,
    dialogue_reset: u64,
    pub recent_outcomes: VecDeque<Value>,
    pub activities: VecDeque<ActivityRecord>,
    pub next_activity_seq: u64,
    pub cumulative_usage: UsageMetrics,
    pub created_ms: u64,
    pub updated_ms: u64,
}

struct DialogueTurn {
    epoch: u64,
    objective: String,
    goal_status: String,
    delivered_reply: String,
}

impl DialogueTurn {
    fn prompt_value(&self) -> Value {
        json!({
            "objective": self.objective,
            "goal_status": self.goal_status,
            "delivered_reply": self.delivered_reply,
        })
    }
}

struct ResidentContext {
    value: Value,
    json_bytes: usize,
}

impl ResidentContext {
    fn new(value: Value) -> Self {
        #[derive(Default)]
        struct ByteCount(usize);
        impl io::Write for ByteCount {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.0 += buf.len();
                Ok(buf.len())
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        // Keep the existing metric (compact JSON bytes, not heap size) without
        // materializing the JSON or walking it during every stats/eviction scan.
        let mut count = ByteCount::default();
        serde_json::to_writer(&mut count, &value).expect("a JSON value fits an infallible writer");
        Self {
            value,
            json_bytes: count.0,
        }
    }
}

impl ProviderSession {
    fn clear_epoch_memory(&mut self) {
        self.reaction.invalidate();
        self.recent_outcomes.clear();
        self.epoch_observations.clear();
        self.epoch_refreshes.clear();
        self.epoch_observation_count = 0;
        self.dialogue_turns.clear();
        self.dialogue_reset = self.dialogue_reset.wrapping_add(1);
    }

    #[allow(clippy::too_many_arguments)]
    fn commit_dialogue(
        &mut self,
        generation: u64,
        epoch: u64,
        reset: u64,
        objective: &str,
        goal_status: &str,
        reply: &str,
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
        self.dialogue_turns.push_back(DialogueTurn {
            epoch,
            objective: prompt_bounded_text(objective, 440),
            goal_status: goal_status.to_owned(),
            delivered_reply: prompt_bounded_text(reply, 420),
        });
    }

    fn recall_dialogue(&self, epoch: u64) -> Option<String> {
        if epoch == 0 || self.memory_epoch != epoch {
            return None;
        }
        let mut turns = VecDeque::new();
        let mut result = None;
        for turn in self
            .dialogue_turns
            .iter()
            .rev()
            .filter(|t| t.epoch == epoch)
            .take(3)
        {
            turns.push_front(turn.prompt_value());
            let record = json!({"prior_dialogue": turns}).to_string();
            if record.len() > 1024 {
                break;
            }
            result = Some(record);
        }
        result
    }

    fn context(&self) -> Option<&Value> {
        self.latest_context.as_ref().map(|ctx| &ctx.value)
    }

    fn set_context(&mut self, value: &Value) {
        self.latest_context = Some(ResidentContext::new(value.clone()));
    }

    pub fn summary_json(&self) -> Value {
        let (ep, rev) = self
            .context()
            .map(|c| {
                (
                    c["epoch"].as_u64().unwrap_or(self.last_known_epoch),
                    c["rev"].as_u64().unwrap_or(self.last_known_rev),
                )
            })
            .unwrap_or((self.last_known_epoch, self.last_known_rev));
        json!({
            "provider_session_id": self.provider_session_id,
            "g2a_session_id": self.g2a_session_id,
            "tenant_id": self.tenant_id,
            "player_id": self.player_id,
            "game_instance_id": self.game_instance_id,
            "slot_id": self.slot_id,
            "state": self.state,
            "planner_mode": self.planner_mode,
            "auto_submit": self.auto_submit,
            "auto_react_events": self.auto_react_events,
            "transport": self.endpoint.describe(),
            "capabilities_count": self.capabilities.len(),
            "latest_epoch": ep,
            "latest_rev": rev,
            "context_resident": self.latest_context.is_some(),
            "context_evicted": self.context_evicted,
            "active_goals_in_flight": self.active_goals_in_flight,
            "last_active_ms": self.last_active_ms,
            "active_goal_objective": self.active_goal_objective,
            "active_goal_round": self.active_goal_round,
            "pending_confirmation_queue_id": self.pending_confirmation_queue.as_ref().and_then(|q| q["queue_id"].as_str()),
            "latest_activity_seq": self.next_activity_seq.saturating_sub(1),
            "cumulative_usage": self.cumulative_usage.to_json(),
            "created_ms": self.created_ms,
            "updated_ms": self.updated_ms,
        })
    }
}

struct ActiveGoalFlightGuard {
    arc_s: Arc<Mutex<ProviderSession>>,
    generation: u64,
}

impl Drop for ActiveGoalFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut s) = self.arc_s.lock() {
            s.active_goals_in_flight = s.active_goals_in_flight.saturating_sub(1);
            if s.goal_generation == self.generation {
                s.active_goal_objective = None;
                s.active_goal_round = 0;
                s.active_goal_queue_id = None;
            }
            s.last_active_ms = now_ms();
        }
    }
}

pub struct ProviderService {
    pub config: ProviderConfig,
    pub store: Arc<ProviderStore>,
    pub relay: Arc<RelayBridge>,
    memory_remote: MemoryRemote,
    endpoint_negotiation: Arc<EndpointNegotiation>,
    runtime_ai: RwLock<Option<AiEndpointConfig>>,
    runtime_planner_mode: RwLock<String>,
    sessions: RwLock<HashMap<String, Arc<Mutex<ProviderSession>>>>,
    g2a_index: RwLock<HashMap<String, String>>,
    total_evictions: AtomicU64,
    total_evicted_bytes: AtomicU64,
    total_rehydrations: AtomicU64,
    total_context_queries: Arc<AtomicU64>,
    total_act_while_querying: AtomicU64,
}

impl ProviderService {
    pub fn new(config: ProviderConfig) -> Result<Arc<Self>, String> {
        Self::new_with_memory(config, MemorySearchConfig::default())
    }

    pub fn new_with_memory(
        config: ProviderConfig,
        memory: MemorySearchConfig,
    ) -> Result<Arc<Self>, String> {
        let store = Arc::new(ProviderStore::open(&config.db_path)?);
        let endpoint_negotiation = Arc::new(EndpointNegotiation::load(store.clone()));
        let relay = Arc::new(RelayBridge::new());
        let initial_ai = config.ai.clone().or_else(|| {
            let raw = store.load_setting(SETTINGS_KEY_AI_CONFIG)?;
            let parsed: Value = serde_json::from_str(&raw).ok()?;
            AiEndpointConfig::from_persisted_json(&parsed)
        });
        let warm_persisted_ai = if config.ai.is_none() {
            initial_ai.clone()
        } else {
            None
        };
        if let Some(ref ai_cfg) = config.ai {
            store.save_setting(
                SETTINGS_KEY_AI_CONFIG,
                &ai_cfg.to_persisted_json().to_string(),
            );
        }
        if let Some(w_cfg) =
            warm_persisted_ai.filter(|cfg| !endpoint_negotiation.has_working_proto(cfg))
        {
            warm_up_ai_endpoint_async(endpoint_negotiation.clone(), w_cfg);
        }
        let initial_planner = config.planner_mode.clone();
        let svc = Arc::new(Self {
            config,
            store,
            relay: relay.clone(),
            memory_remote: MemoryRemote::new(memory),
            endpoint_negotiation,
            runtime_ai: RwLock::new(initial_ai),
            runtime_planner_mode: RwLock::new(initial_planner),
            sessions: RwLock::new(HashMap::new()),
            g2a_index: RwLock::new(HashMap::new()),
            total_evictions: AtomicU64::new(0),
            total_evicted_bytes: AtomicU64::new(0),
            total_rehydrations: AtomicU64::new(0),
            total_context_queries: Arc::new(AtomicU64::new(0)),
            total_act_while_querying: AtomicU64::new(0),
        });
        let weak = Arc::downgrade(&svc);
        relay.set_event_callback(Arc::new(move |hub_id, ev| {
            if let Some(strong) = weak.upgrade() {
                strong.handle_hub_event(&hub_id, ev);
            }
        }));
        Ok(svc)
    }

    /// Called once by the daemon at boot. Only an opted-in loopback model is contacted.
    pub fn preload_local_memory_model(&self) {
        let _ = self.memory_remote.preload_local_model();
    }

    pub fn current_planner_mode(&self) -> String {
        self.runtime_planner_mode
            .read()
            .map(|m| m.clone())
            .unwrap_or_else(|_| self.config.planner_mode.clone())
    }

    pub fn current_ai_config(&self) -> Option<AiEndpointConfig> {
        self.runtime_ai.read().ok().and_then(|g| g.clone())
    }

    pub fn update_ai_config(&self, req: Value) -> Result<Value, String> {
        if let Some(pm) = req["planner_mode"].as_str().map(str::trim) {
            if pm == "rules" {
                return Err("rule_planner_prohibited: provider agent is strictly game-agnostic and requires an external AI endpoint".to_string());
            }
            if matches!(pm, "auto" | "llm") {
                if let Ok(mut w) = self.runtime_planner_mode.write() {
                    *w = pm.to_string();
                }
                if let Ok(map) = self.sessions.read() {
                    for arc_s in map.values() {
                        if let Ok(mut s) = arc_s.lock() {
                            s.planner_mode = pm.to_string();
                        }
                    }
                }
            }
        }

        if req["clear"].as_bool() == Some(true) {
            if let Ok(mut w) = self.runtime_ai.write() {
                *w = None;
            }
            self.store.delete_setting(SETTINGS_KEY_AI_CONFIG);
            return Ok(self.info_json());
        }

        if let Some(raw_url) = req["base_url"].as_str().map(str::trim) {
            if raw_url.is_empty() {
                if let Ok(mut w) = self.runtime_ai.write() {
                    *w = None;
                }
                self.store.delete_setting(SETTINGS_KEY_AI_CONFIG);
            } else {
                let prev = self.current_ai_config();
                let model = req["model"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| prev.as_ref().map(|p| p.model.clone()))
                    .unwrap_or_else(|| "gpt-6.2-sol".to_string());
                let api_key = match req["api_key"].as_str() {
                    Some("__KEEP__") => {
                        prev.as_ref().map(|p| p.api_key.clone()).unwrap_or_default()
                    }
                    Some(k) if k.is_empty() && req["keep_existing_key"].as_bool() == Some(true) => {
                        prev.as_ref().map(|p| p.api_key.clone()).unwrap_or_default()
                    }
                    Some(k) => k.trim().to_string(),
                    None => prev.as_ref().map(|p| p.api_key.clone()).unwrap_or_default(),
                };
                let timeout_ms = req["timeout_ms"]
                    .as_u64()
                    .or_else(|| prev.as_ref().map(|p| p.timeout_ms))
                    .unwrap_or(90_000);
                let request_profile = req["request_profile"]
                    .as_str()
                    .map(str::trim)
                    .filter(|p| matches!(*p, "standard" | "minimal"))
                    .map(str::to_string)
                    .or_else(|| prev.as_ref().map(|p| p.request_profile.clone()))
                    .unwrap_or_else(|| "standard".to_string());
                let api_style = req["api_style"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| matches!(*s, "auto" | "chat_completions" | "responses"))
                    .map(str::to_string)
                    .or_else(|| prev.as_ref().map(|p| p.api_style.clone()))
                    .unwrap_or_else(|| "auto".to_string());

                let next_cfg = AiEndpointConfig {
                    base_url: raw_url.to_string(),
                    api_key,
                    model,
                    timeout_ms,
                    request_profile,
                    api_style,
                };

                if req["verify"].as_bool() == Some(true) {
                    verify_ai_connectivity(&self.endpoint_negotiation, &next_cfg)?;
                } else if !self.endpoint_negotiation.has_working_proto(&next_cfg) {
                    warm_up_ai_endpoint_async(self.endpoint_negotiation.clone(), next_cfg.clone());
                }

                self.store.save_setting(
                    SETTINGS_KEY_AI_CONFIG,
                    &next_cfg.to_persisted_json().to_string(),
                );
                if let Ok(mut w) = self.runtime_ai.write() {
                    *w = Some(next_cfg);
                }
            }
        }
        Ok(self.info_json())
    }

    pub fn memory_stats_json(&self) -> Value {
        let mut active_sessions = 0usize;
        let mut resident_context_sessions = 0usize;
        let mut evicted_idle_sessions = 0usize;
        let mut in_flight_goal_sessions = 0usize;
        let mut resident_context_bytes = 0usize;

        if let Ok(list) = self
            .sessions
            .read()
            .map(|m| m.values().cloned().collect::<Vec<_>>())
        {
            active_sessions = list.len();
            for arc_s in list {
                if let Ok(s) = arc_s.lock() {
                    if s.active_goals_in_flight > 0 {
                        in_flight_goal_sessions += 1;
                    }
                    if let Some(ref ctx) = s.latest_context {
                        resident_context_sessions += 1;
                        resident_context_bytes += ctx.json_bytes;
                    } else if s.context_evicted {
                        evicted_idle_sessions += 1;
                    }
                }
            }
        }

        json!({
            "ok": true,
            "idle_evict_ms": self.config.idle_evict_ms,
            "active_sessions": active_sessions,
            "resident_context_sessions": resident_context_sessions,
            "evicted_idle_sessions": evicted_idle_sessions,
            "in_flight_goal_sessions": in_flight_goal_sessions,
            "resident_context_bytes": resident_context_bytes,
            "prewarm_cached_entries": 0,
            "total_evictions": self.total_evictions.load(Ordering::Relaxed),
            "total_evicted_bytes": self.total_evicted_bytes.load(Ordering::Relaxed),
            "total_rehydrations": self.total_rehydrations.load(Ordering::Relaxed),
            "total_context_queries": self.total_context_queries.load(Ordering::Relaxed),
            "total_act_while_querying": self.total_act_while_querying.load(Ordering::Relaxed),
        })
    }

    /// Unloads `latest_context` from RAM for idle sessions (`active_goals_in_flight == 0` and no pending
    /// confirmation queue) whose `last_active_ms` exceeds `max_idle_ms`, allowing a single provider server
    /// to hold thousands of idle connected players with ~0 resident context RAM.
    pub fn evict_idle_sessions(&self, max_idle_ms: u64) -> Value {
        let now = now_ms();
        let mut evicted_now = 0u64;
        let mut freed_bytes_now = 0u64;

        let list: Vec<Arc<Mutex<ProviderSession>>> = self
            .sessions
            .read()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();

        for arc_s in list {
            let Ok(mut s) = arc_s.lock() else {
                continue;
            };
            if s.state == "closed" {
                continue;
            }
            let idle_for = now.saturating_sub(s.last_active_ms);
            let eligible = s.active_goals_in_flight == 0
                && s.active_goal_round == 0
                && s.active_goal_objective.is_none()
                && s.active_goal_queue_id.is_none()
                && s.confirmation_queue_id.is_none()
                && !s.reaction.has_pending()
                && s.pending_confirmation_queue.is_none()
                && idle_for >= max_idle_ms;

            if eligible && (s.latest_context.is_some() || !s.context_evicted) {
                if let Some(prev_ctx) = s.latest_context.take() {
                    let ep = prev_ctx.value["epoch"]
                        .as_u64()
                        .unwrap_or(s.last_known_epoch);
                    let rev = prev_ctx.value["rev"].as_u64().unwrap_or(s.last_known_rev);
                    s.last_known_epoch = ep;
                    s.last_known_rev = rev;
                    freed_bytes_now += prev_ctx.json_bytes as u64;
                    evicted_now += 1;
                }
                s.context_evicted = true;
                s.recent_outcomes.shrink_to_fit();
                s.epoch_observations.shrink_to_fit();
                s.epoch_refreshes.shrink_to_fit();
                s.activities.shrink_to_fit();
            }
        }

        if evicted_now > 0 {
            self.total_evictions
                .fetch_add(evicted_now, Ordering::Relaxed);
            self.total_evicted_bytes
                .fetch_add(freed_bytes_now, Ordering::Relaxed);
        }

        json!({
            "evicted_now": evicted_now,
            "freed_bytes_now": freed_bytes_now,
            "max_idle_ms": max_idle_ms,
            "memory_stats": self.memory_stats_json(),
        })
    }

    pub fn info_json(&self) -> Value {
        let active_count = self.sessions.read().map(|m| m.len()).unwrap_or(0);
        let live_ai = self.current_ai_config();
        let live_planner = self.current_planner_mode();
        let mem_stats = self.memory_stats_json();
        json!({
            "ok": true,
            "provider_id": self.config.provider_id,
            "provider_name": self.config.provider_name,
            "g2a_version": g2a_origin::G2A_WIRE_VERSION,
            "rule_neutral": true,
            "execution_philosophy": "act_while_thinking_pipelined",
            "micro_batch_fast_steps": ThinkingTempo::FastIntuition.default_step_cap(),
            "micro_batch_reflect_steps": ThinkingTempo::DeepReflect.default_step_cap(),
            "closed_loop_max_rounds": MAX_GOAL_ROUNDS,
            "planner_mode": live_planner,
            "ai_configured": live_ai.is_some(),
            "ai_model": live_ai.as_ref().map(|a| a.model.as_str()),
            "ai_base_url": live_ai.as_ref().map(|a| a.base_url.as_str()),
            "ai_request_profile": live_ai.as_ref().map(|a| a.request_profile.as_str()),
            "ai_api_style": live_ai.as_ref().map(|a| a.api_style.as_str()),
            "ai_has_key": live_ai.as_ref().is_some_and(|a| !a.api_key.trim().is_empty()),
            "active_sessions": active_count,
            "connected_hubs": self.relay.connected_hubs_count(),
            "idle_evict_ms": self.config.idle_evict_ms,
            "memory_stats": mem_stats,
            "pricing": {
                "base_credits_per_call": self.config.pricing.base_credits_per_call,
                "credits_per_1k_tokens": self.config.pricing.credits_per_1k_tokens,
            }
        })
    }

    pub fn open_session(&self, req: Value) -> Result<Value, String> {
        let slot_id = req["slot_id"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "slot_id_required".to_string())?
            .to_string();
        let tenant_id = req["tenant_id"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("default")
            .to_string();
        let core_token = req["core_token"]
            .as_str()
            .unwrap_or(&self.config.provider_id)
            .to_string();

        let endpoint = if let Some(hub_id) = req["hub_id"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            CoreEndpoint::Relay {
                hub_id: hub_id.to_string(),
                core_token,
                relay: self.relay.clone(),
            }
        } else if let Some(core_url) = req["core_url"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            CoreEndpoint::Direct {
                core_url: core_url.to_string(),
                core_token,
            }
        } else {
            return Err("either_core_url_or_hub_id_required".to_string());
        };

        let requested_scope = if req["requested_scope"].is_object() {
            req["requested_scope"].clone()
        } else {
            json!({
                "allow_chat": true,
                "allow_visual": false,
                "allow_audio": false,
            })
        };

        let mut auth_payload = json!({
            "slot_id": slot_id,
            "requested_scope": requested_scope,
            "extensions": [
                {"name": "org.g2a.narrative.timeline.v1", "required": false},
                {"name": reaction::EXTENSION, "required": false}
            ],
        });
        if let Some(pid) = req["player_id"].as_str().filter(|s| !s.is_empty()) {
            auth_payload["player_id"] = json!(pid);
        }
        if let Some(fid) = req["faction_id"].as_str().filter(|s| !s.is_empty()) {
            auth_payload["faction_id"] = json!(fid);
        }

        let auth_res = endpoint
            .call_core("session.authorize", None, auth_payload)
            .map_err(|e| {
                format!(
                    "authorize_failed: {}",
                    e["message"].as_str().unwrap_or(&e.to_string())
                )
            })?;

        verify_authorize_digests(&auth_res)?;

        let g2a_session_id = auth_res["session_id"]
            .as_str()
            .ok_or_else(|| "missing_session_id".to_string())?
            .to_string();
        let frozen_scope = auth_res["frozen_scope"].clone();
        let scope_digest = auth_res["scope_digest"].as_str().unwrap_or("").to_string();
        let capabilities = auth_res["capability_table"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let player_id = frozen_scope["player_id"]
            .as_str()
            .unwrap_or("local-player")
            .to_string();
        let game_instance_id = frozen_scope["game_instance_id"]
            .as_str()
            .unwrap_or("default-game")
            .to_string();

        let initial_ctx = endpoint
            .call_core("context.pull", Some(&g2a_session_id), json!({}))
            .ok();

        let default_planner = self.current_planner_mode();
        let planner_mode = req["planner_mode"]
            .as_str()
            .filter(|m| matches!(*m, "auto" | "llm"))
            .unwrap_or(&default_planner)
            .to_string();

        let ai_override = parse_ai_override(&req["ai_endpoint"]);
        let auto_submit = req["auto_submit"].as_bool().unwrap_or(true);
        let auto_react_events = req["auto_react_events"].as_bool().unwrap_or(true);

        let provider_session_id = format!("psess-{}", id().map_err(|e| e.to_string())?);
        let namespace =
            ProviderStore::compute_namespace(&tenant_id, &player_id, &game_instance_id, &slot_id);
        let ts = now_ms();
        let init_ep = initial_ctx
            .as_ref()
            .and_then(|c| c["epoch"].as_u64())
            .unwrap_or(0);
        let init_rev = initial_ctx
            .as_ref()
            .and_then(|c| c["rev"].as_u64())
            .unwrap_or(0);
        let sess = ProviderSession {
            provider_session_id: provider_session_id.clone(),
            g2a_session_id: g2a_session_id.clone(),
            tenant_id,
            player_id,
            game_instance_id,
            slot_id,
            namespace,
            scope_digest,
            frozen_scope,
            capabilities,
            endpoint,
            planner_mode,
            ai_override,
            auto_submit,
            auto_react_events,
            reaction: reaction::ReactionState::new(
                auth_res["negotiated_extensions"]
                    .as_array()
                    .is_some_and(|exts| exts.iter().any(|ext| ext == reaction::EXTENSION)),
            ),
            state: "active".to_string(),
            latest_context: initial_ctx.map(ResidentContext::new),
            context_evicted: false,
            last_known_epoch: init_ep,
            last_known_rev: init_rev,
            active_goals_in_flight: 0,
            last_active_ms: ts,
            last_reacted_key: None,
            goal_generation: 0,
            active_goal_objective: None,
            active_goal_round: 0,
            active_goal_queue_id: None,
            confirmation_queue_id: None,
            pending_confirmation_queue: None,
            memory_epoch: init_ep,
            epoch_observations: VecDeque::new(),
            epoch_refreshes: VecDeque::new(),
            epoch_observation_count: 0,
            dialogue_turns: VecDeque::new(),
            dialogue_reset: 0,
            recent_outcomes: VecDeque::new(),
            activities: VecDeque::new(),
            next_activity_seq: 1,
            cumulative_usage: UsageMetrics::default(),
            created_ms: ts,
            updated_ms: ts,
        };
        let summary = sess.summary_json();
        let arc_sess = Arc::new(Mutex::new(sess));

        if let Ok(mut map) = self.sessions.write() {
            map.insert(provider_session_id.clone(), arc_sess);
        }
        if let Ok(mut idx) = self.g2a_index.write() {
            idx.insert(g2a_session_id, provider_session_id);
        }
        Ok(summary)
    }

    pub fn list_sessions(&self, tenant_filter: Option<&str>) -> Value {
        let mut items = Vec::new();
        if let Ok(map) = self.sessions.read() {
            for arc_s in map.values() {
                if let Ok(s) = arc_s.lock() {
                    if tenant_filter.is_none_or(|tf| s.tenant_id == tf) {
                        items.push(s.summary_json());
                    }
                }
            }
        }
        json!({ "sessions": items })
    }

    pub fn clear_slot_memories(&self, slot_id: &str) -> Result<Value, String> {
        let deleted = self.store.clear_memories_for_slot(slot_id)?;
        self.memory_remote.clear_local_cache();
        let filter = slot_id.trim();
        if let Ok(map) = self.sessions.read() {
            for arc_s in map.values() {
                if let Ok(mut s) = arc_s.lock() {
                    if filter.is_empty() || s.slot_id == filter {
                        s.clear_epoch_memory();
                    }
                }
            }
        }
        Ok(json!({
            "cleared": true,
            "slot_id": filter,
            "deleted_rows": deleted,
        }))
    }

    pub fn get_session(&self, provider_session_id: &str) -> Result<Value, String> {
        let arc_s = self.lookup_session(provider_session_id)?;
        let s = arc_s.lock().map_err(|_| "session_poisoned".to_string())?;
        Ok(s.summary_json())
    }

    pub fn get_activity_since(
        &self,
        provider_session_id: &str,
        since_seq: u64,
    ) -> Result<Value, String> {
        let arc_s = self.lookup_session(provider_session_id)?;
        let s = arc_s.lock().map_err(|_| "session_poisoned".to_string())?;
        let acts: Vec<Value> = s
            .activities
            .iter()
            .filter(|a| a.seq > since_seq)
            .map(ActivityRecord::to_json)
            .collect();
        Ok(json!({
            "provider_session_id": s.provider_session_id,
            "tenant_id": s.tenant_id,
            "latest_seq": s.next_activity_seq.saturating_sub(1),
            "activities": acts,
        }))
    }

    pub fn set_session_state(
        &self,
        provider_session_id: &str,
        new_state: &str,
    ) -> Result<Value, String> {
        if !matches!(new_state, "active" | "suspended") {
            return Err("invalid_session_state".to_string());
        }
        let arc_s = self.lookup_session(provider_session_id)?;
        let mut s = arc_s.lock().map_err(|_| "session_poisoned".to_string())?;
        if s.state == "closed" {
            return Err("session_not_found".to_string());
        }
        s.state = new_state.to_string();
        if new_state != "active" {
            s.reaction.pause();
            interrupt_goal(&mut s);
        } else {
            s.reaction.resume();
        }
        s.updated_ms = now_ms();
        Ok(s.summary_json())
    }

    pub fn close_session(&self, provider_session_id: &str) -> Result<Value, String> {
        let arc_s = {
            let mut map = self
                .sessions
                .write()
                .map_err(|_| "sessions_poisoned".to_string())?;
            map.remove(provider_session_id)
                .ok_or_else(|| "session_not_found".to_string())?
        };
        let (g2a_sid, endpoint) = {
            let mut s = arc_s.lock().map_err(|_| "session_poisoned".to_string())?;
            s.state = "closed".to_string();
            s.clear_epoch_memory();
            interrupt_goal(&mut s);
            (s.g2a_session_id.clone(), s.endpoint.clone())
        };
        if let Ok(mut idx) = self.g2a_index.write() {
            idx.remove(&g2a_sid);
        }
        let _ = endpoint.call_core("session.close", Some(&g2a_sid), json!({}));
        Ok(json!({
            "closed": true,
            "provider_session_id": provider_session_id,
            "g2a_session_id": g2a_sid,
        }))
    }

    /// Universal, rule-neutral "Act-While-Thinking" (边做边想) closed-loop engine:
    /// 1. SSE can send `reply_text` early after a step arrives; zero-step replies wait for the full plan.
    /// 2. Fast-Intuition micro-batches (`1..4` steps, low reasoning effort) start authorized steps promptly.
    /// 3. Parallel Lookahead Thread overlaps Round `r+1` AI thinking concurrently with Round `r` game animation!
    /// 4. Automatic Deep-Reflect mode (`1..8` steps + playful companion banter) activates when action execution fails.
    pub fn invoke_session(&self, provider_session_id: &str, req: Value) -> Result<Value, String> {
        self.invoke_session_inner(provider_session_id, req, None, None)
    }

    fn invoke_session_inner(
        &self,
        provider_session_id: &str,
        req: Value,
        reserved_generation: Option<u64>,
        reaction_baseline: Option<reaction_evidence::ReactionBaseline>,
    ) -> Result<Value, String> {
        let arc_s = self.lookup_session(provider_session_id)?;
        let command_override = req["command"]
            .as_str()
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(str::to_string);

        let (
            psid,
            g2a_sid,
            tenant_id,
            player_id,
            slot_id,
            namespace,
            planner_mode,
            ai_override,
            capabilities,
            frozen_scope,
            endpoint,
            default_auto_submit,
            initial_outcomes,
            my_gen,
        ) = {
            let mut s = arc_s.lock().map_err(|_| "session_poisoned".to_string())?;
            if s.state != "active" {
                return Err(format!("session_not_active: {}", s.state));
            }
            if let Some(expected) = reserved_generation {
                if s.goal_generation != expected {
                    return Err("stale_goal_generation_superseded".to_string());
                }
            } else {
                if command_override.is_some() {
                    s.reaction.resume();
                } else {
                    s.reaction.invalidate();
                }
                interrupt_goal(&mut s);
                s.active_goal_objective = command_override.clone();
                s.active_goal_round = 1;
            }
            s.active_goals_in_flight += 1;
            s.last_active_ms = now_ms();
            let gen_id = s.goal_generation;
            (
                s.provider_session_id.clone(),
                s.g2a_session_id.clone(),
                s.tenant_id.clone(),
                s.player_id.clone(),
                s.slot_id.clone(),
                s.namespace.clone(),
                s.planner_mode.clone(),
                s.ai_override.clone(),
                s.capabilities.clone(),
                s.frozen_scope.clone(),
                s.endpoint.clone(),
                s.auto_submit,
                s.recent_outcomes.iter().cloned().collect::<Vec<Value>>(),
                gen_id,
            )
        };
        let _flight_guard = ActiveGoalFlightGuard {
            arc_s: Arc::clone(&arc_s),
            generation: my_gen,
        };

        let mut cur_context = if req["context"].is_object() {
            req["context"].clone()
        } else {
            endpoint
                .call_core("context.pull", Some(&g2a_sid), json!({}))
                .map_err(|e| {
                    format!(
                        "context_pull_failed: {}",
                        e["message"].as_str().unwrap_or(&e.to_string())
                    )
                })?
        };

        let mut objective = command_override
            .clone()
            .or_else(|| {
                cur_context["player_command"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "Inspect current game state and assist player".to_string());

        let trigger = req["trigger"]
            .as_str()
            .filter(|t| matches!(*t, "player_command" | "proactive"))
            .unwrap_or_else(|| {
                if command_override.is_some() || cur_context["player_command"].is_string() {
                    "player_command"
                } else {
                    "proactive"
                }
            })
            .to_string();
        let automatic_reaction = reserved_generation.is_some() && trigger == "proactive";
        if automatic_reaction {
            objective = reaction::OBJECTIVE.to_owned();
        }
        // Restrict only this automatic turn's planning/validation view. The Hub's
        // original frozen authorization and confirmation checks remain authoritative.
        let frozen_scope = if automatic_reaction {
            reaction::companion_scope(&frozen_scope)
        } else {
            frozen_scope
        };
        let planner_command = (trigger == "player_command").then(|| objective.clone());

        let auto_submit = req["auto_submit"].as_bool().unwrap_or(default_auto_submit);
        let max_rounds = if automatic_reaction {
            2
        } else {
            req["max_rounds"]
                .as_u64()
                .map(|n| (n as usize).clamp(1, 48))
                .unwrap_or(if auto_submit { MAX_GOAL_ROUNDS } else { 1 })
        };
        let max_plan_steps = if automatic_reaction {
            4
        } else {
            MAX_PLAN_STEPS_PER_ROUND
        };

        let live_ai = self.current_ai_config();
        let goal_epoch = cur_context["epoch"].as_u64().unwrap_or(0);
        let goal_fence = GoalFence::new(&arc_s, my_gen, goal_epoch);
        if ai_override.is_none() && live_ai.is_none() {
            let notice = "⚠️ 服务商伴玩智能体保持 100% 规则中立（内置零具体游戏规则），尚未连接后置 AI 推理服务（组件 6）。请先在本地商业化聚合平台 (http://127.0.0.1:19300) 填写后置 AI 端点与 API Key。";
            if auto_submit && frozen_scope["allow_chat"].as_bool() == Some(true) {
                if goal_fence.is_live() {
                    let _ = self.deliver_chat(&endpoint, &g2a_sid, "player_only", notice);
                }
            }
            return Err(
                "ai_endpoint_not_configured: 请先在商业化聚合平台配置后置 AI 推理端点与 API Key"
                    .to_string(),
            );
        }

        let goal_id = format!("goal-{}", &id().map_err(|e| e.to_string())?[..12]);
        let allow_chat = frozen_scope["allow_chat"].as_bool() == Some(true);

        let mut initial_outcomes_checked = initial_outcomes;
        let dialogue_reset;
        {
            let mut s = arc_s.lock().map_err(|_| "session_poisoned".to_string())?;
            if s.state != "active" || s.goal_generation != my_gen {
                return Err("stale_goal_generation_superseded".to_string());
            }
            if goal_epoch != 0 && s.memory_epoch != 0 && goal_epoch < s.memory_epoch {
                return Err("stale_goal_epoch_superseded".to_string());
            }
            let mut init_rev = cur_context["rev"].as_u64().unwrap_or(0);
            if goal_epoch == s.last_known_epoch && init_rev < s.last_known_rev {
                // A push arriving after reservation must refresh this automatic
                // reaction, not consume the event and silently discard the task.
                if automatic_reaction {
                    if let Some(latest) = s.context().filter(|ctx| {
                        ctx["epoch"].as_u64() == Some(goal_epoch)
                            && ctx["rev"].as_u64() == Some(s.last_known_rev)
                    }) {
                        cur_context = latest.clone();
                        init_rev = s.last_known_rev;
                    } else {
                        return Err("stale_goal_revision_superseded".to_string());
                    }
                } else {
                    return Err("stale_goal_revision_superseded".to_string());
                }
            }
            if goal_epoch != 0 && s.memory_epoch != 0 && goal_epoch > s.memory_epoch {
                s.clear_epoch_memory();
                initial_outcomes_checked.clear();
            }
            if goal_epoch > s.memory_epoch {
                s.memory_epoch = goal_epoch;
            }
            s.last_known_epoch = goal_epoch.max(s.last_known_epoch);
            s.last_known_rev = init_rev;
            s.set_context(&cur_context);
            if s.context_evicted {
                self.total_rehydrations.fetch_add(1, Ordering::Relaxed);
            }
            s.context_evicted = false;
            s.active_goal_objective = Some(objective.clone());
            s.active_goal_round = 1;
            dialogue_reset = s.dialogue_reset;
        }

        let mut remaining_actions = if automatic_reaction {
            4
        } else {
            MAX_GOAL_TOTAL_ACTIONS
        };
        let mut plan_summary = String::new();
        let mut runtime_feedback = if automatic_reaction {
            Some(reaction_evidence::feedback(reaction_baseline, &cur_context))
        } else {
            None
        };
        let prior_command_outcomes: Vec<Value> = initial_outcomes_checked;
        let mut goal_outcomes: Vec<Value> = Vec::new();
        let mut goal_memory_ids = HashSet::new();
        let mut failed_fingerprints: HashSet<String> = HashSet::new();
        let mut goal_progress = GoalProgress::default();
        let mut diagnostic_observations = 0;
        let mut idle_rounds = 0usize;
        let mut repeat_failures = 0usize;
        let mut consecutive_stalls = 0usize;
        let mut next_tempo = if max_rounds > 1 {
            ThinkingTempo::OpeningImpulse
        } else {
            ThinkingTempo::FastIntuition
        };
        let mut prestarted_stream_rx: Option<Receiver<StreamPlanEvent>> = None;

        let shared_usage = Arc::new(Mutex::new(UsageMetrics::default()));
        let mut chat_deliveries = ChatDeliveries::default();
        let mut all_submitted_steps: Vec<Value> = Vec::new();
        let mut all_step_receipts: Vec<Value> = Vec::new();
        let mut last_queue_id: Option<String> = None;
        let mut last_queue_state: Option<String> = None;
        let mut last_intent_summary = String::new();
        let mut last_reply_text: Option<String> = None;
        let mut last_delivered_chat: Option<String> = None;
        let mut fallback_intermediate_reply: Option<(String, String)> = None;
        let mut stalled_goal_reply = None;
        let mut last_activity_seq: u64 = 0;
        let mut rounds_executed = 0usize;
        let mut final_goal_status = "continue".to_string();
        let mut last_round_base_rev = cur_context["rev"].as_u64().unwrap_or(0);
        let mut prev_round_dispatched_steps = 0;
        let mut goal_matched_cold_slices = cur_context["matched_cold_slices"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        let mut queried_cold_slices: serde_json::Map<String, Value> = serde_json::Map::new();
        let query_budget = Arc::new(Mutex::new(QueryBudget::default()));
        let mut act_while_querying_rounds = 0usize;
        let live_memory_goal = || goal_fence.is_live();
        // `planner_command` is only populated for an explicit player command.
        let start_remote_memory = || {
            planner_command.as_ref()?;
            self.memory_remote.start(&namespace, &live_memory_goal)
        };

        if !auto_submit {
            let attempt = start_remote_memory();
            let recalled = self.compose_epoch_memories_ranked(
                &arc_s,
                &namespace,
                goal_epoch,
                &cur_context,
                &prior_command_outcomes,
                &goal_memory_ids,
                planner_command.as_deref(),
                attempt.as_ref().map_or(MemoryRanking::Local, |remote| {
                    MemoryRanking::Remote(remote, None)
                }),
            );
            drop(attempt);
            if !goal_fence.is_live() {
                return Err("stale_goal_generation_superseded".into());
            }
            let live_ai_once = self.current_ai_config();
            let goal_view = ActiveGoalPromptView {
                goal_id: goal_id.clone(),
                objective: objective.clone(),
                round: 1,
                max_rounds: 1,
                max_plan_steps,
                remaining_actions,
                tempo: ThinkingTempo::FastIntuition,
                consecutive_stalls: 0,
                plan_summary: String::new(),
                runtime_feedback: None,
                in_flight_steps: Vec::new(),
                queried_cold_slices: None,
            };
            let recent_tail: Vec<Value> = goal_outcomes
                .iter()
                .rev()
                .take(32)
                .cloned()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            let plan = match plan_turn(
                &self.endpoint_negotiation,
                &planner_mode,
                live_ai_once.as_ref(),
                ai_override.as_ref(),
                &capabilities,
                &frozen_scope,
                &cur_context,
                Some(&goal_view),
                planner_command.as_deref(),
                &recalled,
                &recent_tail,
            ) {
                Ok(p) => p,
                Err(err) => {
                    self.clear_goal_if_current(&arc_s, my_gen);
                    return Err(err);
                }
            };
            self.store.record_usage(&tenant_id, &plan.usage);
            let queue_steps: Vec<Value> = plan
                .steps
                .iter()
                .enumerate()
                .map(|(i, st)| st.to_queue_step(i))
                .collect();
            self.update_session_progress(&arc_s, my_gen, &cur_context, None, &[]);
            let seq = self.record_goal_activity(
                &arc_s,
                &trigger,
                &plan.intent_summary,
                &plan.goal_status,
                None,
                None,
                plan.reply_text.clone(),
                queue_steps.len(),
                &plan.usage,
            )?;
            self.clear_goal_if_current(&arc_s, my_gen);
            return Ok(json!({
                "provider_session_id": psid,
                "g2a_session_id": g2a_sid,
                "goal_id": goal_id,
                "rounds_executed": 1,
                "activity_seq": seq,
                "trigger": trigger,
                "intent_summary": plan.intent_summary,
                "plan_summary": plan.plan_summary,
                "goal_status": plan.goal_status,
                "reply_text": plan.reply_text,
                "steps": queue_steps,
                "queue_id": Value::Null,
                "queue_state": Value::Null,
                "step_receipts": [],
                "chat_delivered": false,
                "usage": plan.usage.to_json(),
            }));
        }

        let mut goal_ranks = memory_recall::GoalRanks::default();
        for round in 1..=max_rounds {
            if !goal_fence.is_live() {
                final_goal_status = "superseded".to_string();
                break;
            }

            if round > 1 {
                let (pushed_context, can_reuse_relay_context) = arc_s
                    .lock()
                    .ok()
                    .and_then(|s| {
                        let pushed = s.context()?;
                        let p_ep = pushed["epoch"].as_u64().unwrap_or(0);
                        let p_rev = pushed["rev"].as_u64().unwrap_or(0);
                        let can_reuse = prev_round_dispatched_steps == 0
                            && matches!(&endpoint, CoreEndpoint::Relay { .. })
                            && pushed["epoch"].as_u64() == Some(goal_epoch);
                        let is_newer =
                            p_ep != goal_epoch || p_rev > cur_context["rev"].as_u64().unwrap_or(0);
                        Some((is_newer.then(|| pushed.clone()), can_reuse))
                    })
                    .unwrap_or_default();
                if let Some(pushed) = pushed_context {
                    merge_goal_matched_cold_slices(
                        &mut goal_matched_cold_slices,
                        &pushed,
                        goal_epoch,
                    );
                    cur_context = pushed;
                }
                if !can_reuse_relay_context
                    && cur_context["epoch"].as_u64().unwrap_or(0) == goal_epoch
                    && cur_context["rev"].as_u64().unwrap_or(0) <= last_round_base_rev
                {
                    if let Ok(fresh) = endpoint.call_core("context.pull", Some(&g2a_sid), json!({}))
                    {
                        merge_goal_matched_cold_slices(
                            &mut goal_matched_cold_slices,
                            &fresh,
                            goal_epoch,
                        );
                        cur_context = fresh;
                    }
                }
                if cur_context["epoch"].as_u64().unwrap_or(0) != goal_epoch {
                    final_goal_status = "superseded".to_string();
                    break;
                }
                if let Ok(mut s) = arc_s.lock() {
                    if s.goal_generation != my_gen || s.state != "active" {
                        final_goal_status = "superseded".to_string();
                        break;
                    }
                    s.set_context(&cur_context);
                    s.active_goal_round = round;
                }
            }
            last_round_base_rev = cur_context["rev"].as_u64().unwrap_or(0);
            let round_tempo = next_tempo;
            let round_start_brief = cur_context["state_brief"].clone();
            let round_receipt_start = all_step_receipts.len();
            let mut round_has_complete_receipts = true;

            let q_slices_opt = if queried_cold_slices.is_empty() {
                None
            } else {
                Some(queried_cold_slices.clone())
            };

            let query_round = QueryRound {
                endpoint: endpoint.clone(),
                session_id: g2a_sid.clone(),
                slot_id: slot_id.clone(),
                epoch: goal_epoch,
                generation: my_gen,
                session: Arc::clone(&arc_s),
                budget: Arc::clone(&query_budget),
                total_attempts: Arc::clone(&self.total_context_queries),
                result: Arc::new(Mutex::new(None)),
            };
            let (rx, was_prestarted, gear2_slot) = if let Some(pre_rx) = prestarted_stream_rx.take()
            {
                (pre_rx, true, Arc::new(Mutex::new(None)))
            } else {
                let attempt = (round == 1).then(start_remote_memory).flatten();
                let ranking = match attempt.as_ref() {
                    Some(remote) => MemoryRanking::Remote(remote, Some(&mut goal_ranks)),
                    None if round > 1 => MemoryRanking::Continue(&goal_ranks),
                    None => MemoryRanking::Local,
                };
                let recalled = self.compose_epoch_memories_ranked(
                    &arc_s,
                    &namespace,
                    goal_epoch,
                    &cur_context,
                    &prior_command_outcomes,
                    &goal_memory_ids,
                    planner_command.as_deref(),
                    ranking,
                );
                drop(attempt);
                if !goal_fence.is_live() {
                    break;
                }
                let live_ai_round = self.current_ai_config();
                let goal_view = ActiveGoalPromptView {
                    goal_id: goal_id.clone(),
                    objective: objective.clone(),
                    round,
                    max_rounds,
                    max_plan_steps,
                    remaining_actions,
                    tempo: round_tempo,
                    consecutive_stalls,
                    plan_summary: plan_summary.clone(),
                    runtime_feedback: runtime_feedback.clone(),
                    in_flight_steps: Vec::new(),
                    queried_cold_slices: q_slices_opt,
                };
                let recent_tail: Vec<Value> = goal_outcomes
                    .iter()
                    .rev()
                    .take(32)
                    .cloned()
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();

                let auto_prelaunch_gear2 = !automatic_reaction
                    && round == 1
                    && round_tempo == ThinkingTempo::OpeningImpulse
                    && round < max_rounds
                    // A future round must not send archive evidence from an
                    // earlier authorization snapshot before its state refresh.
                    && extract_allowed_timeline_tags(&cur_context).is_empty();
                let (fresh_rx, g2_slot) = spawn_live_plan_stream(
                    Arc::clone(&self.store),
                    Arc::clone(&self.endpoint_negotiation),
                    tenant_id.clone(),
                    Arc::clone(&shared_usage),
                    planner_mode.clone(),
                    live_ai_round,
                    ai_override.clone(),
                    capabilities.clone(),
                    frozen_scope.clone(),
                    goal_prompt_context(&cur_context, &goal_matched_cold_slices),
                    goal_view,
                    planner_command.clone(),
                    recalled,
                    recent_tail,
                    auto_prelaunch_gear2,
                    (round < max_rounds).then(|| query_round.clone()),
                );
                (fresh_rx, false, g2_slot)
            };

            rounds_executed = round;
            let mut early_chat_sent_this_round = false;
            let mut deferred_early_reply = None;
            let mut pending_raw_steps: VecDeque<Value> = VecDeque::new();
            let mut steps_closed = false;
            let mut stream_done: Option<Result<PlanOutput, String>> = None;
            let mut dispatched_steps_this_round = 0usize;
            let mut round_interrupted_replan = false;
            let mut round_interrupted_terminal = false;

            // Sub-90ms Non-Blocking Reflex Companion Presence:
            // Fires asynchronously without delaying Step-0 `queue.submit` by even 1 millisecond!
            if round == 1 && trigger == "player_command" && allow_chat {
                match rx.recv_timeout(Duration::from_millis(85)) {
                    Ok(first_ev) => match first_ev {
                        StreamPlanEvent::EarlyReply(rt) => deferred_early_reply = Some(rt),
                        StreamPlanEvent::Steps(steps) => pending_raw_steps.extend(steps),
                        StreamPlanEvent::StepsClosed(steps) => {
                            pending_raw_steps.extend(steps);
                            steps_closed = true;
                        }
                        StreamPlanEvent::Done(done_res) => {
                            stream_done = Some(done_res);
                        }
                    },
                    Err(RecvTimeoutError::Timeout) => {
                        let reflex = "⚡ 收到！马上行动～";
                        if goal_fence.is_live() {
                            if let Some(h) = self.spawn_deliver_chat(
                                &goal_fence,
                                &endpoint,
                                &g2a_sid,
                                "player_only",
                                reflex,
                            ) {
                                chat_deliveries.track(reflex, h);
                                last_delivered_chat = Some(reflex.to_string());
                            }
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => {
                        stream_done = Some(Err("ai_stream_worker_disconnected".to_string()));
                    }
                }
            }

            let mut handle_early_reply =
                |rt: String, has_steps: bool, deferred: &mut Option<String>| {
                    if round_tempo == ThinkingTempo::VerifyOnly || rt.is_empty() {
                        return;
                    }
                    if !has_steps {
                        // Wait for a validated submission; zero-step replies are decided by Done.
                        *deferred = Some(rt);
                        return;
                    }
                    if allow_chat
                        && !early_chat_sent_this_round
                        && last_delivered_chat.as_deref() != Some(rt.as_str())
                    {
                        if let Some(h) = self.spawn_deliver_chat(
                            &goal_fence,
                            &endpoint,
                            &g2a_sid,
                            "player_only",
                            &rt,
                        ) {
                            chat_deliveries.track(&rt, h);
                            early_chat_sent_this_round = true;
                            last_delivered_chat = Some(rt.clone());
                        }
                    }
                    last_reply_text = Some(rt);
                };

            // === LIVE TOKEN-STREAM MICRO-QUEUE EXECUTION LOOP (边流式生成、边即时走步) ===
            loop {
                if !goal_fence.is_live() || cur_context["epoch"].as_u64().unwrap_or(0) != goal_epoch
                {
                    final_goal_status = "superseded".to_string();
                    round_interrupted_terminal = true;
                    break;
                }

                // 1. Non-blocking drain of all already-buffered events in channel
                while stream_done.is_none() {
                    match rx.try_recv() {
                        Ok(StreamPlanEvent::EarlyReply(rt)) => {
                            handle_early_reply(
                                rt,
                                dispatched_steps_this_round > 0,
                                &mut deferred_early_reply,
                            );
                        }
                        Ok(StreamPlanEvent::Steps(steps)) => pending_raw_steps.extend(steps),
                        Ok(StreamPlanEvent::StepsClosed(steps)) => {
                            pending_raw_steps.extend(steps);
                            steps_closed = true;
                        }
                        Ok(StreamPlanEvent::Done(done_res)) => {
                            stream_done = Some(done_res);
                            break;
                        }
                        Err(_) => break,
                    }
                }

                // 2. If nothing ready to execute yet and stream is still open, wait for next streamed event!
                if pending_raw_steps.is_empty() && stream_done.is_none() {
                    match rx.recv_timeout(Duration::from_millis(25)) {
                        Ok(StreamPlanEvent::EarlyReply(rt)) => {
                            handle_early_reply(
                                rt,
                                dispatched_steps_this_round > 0,
                                &mut deferred_early_reply,
                            );
                            continue;
                        }
                        Ok(StreamPlanEvent::Steps(steps)) => {
                            pending_raw_steps.extend(steps);
                            continue; // Drain a closure that may already be buffered before dispatch.
                        }
                        Ok(StreamPlanEvent::StepsClosed(steps)) => {
                            pending_raw_steps.extend(steps);
                            steps_closed = true;
                        }
                        Ok(StreamPlanEvent::Done(done_res)) => {
                            stream_done = Some(done_res);
                        }
                        Err(RecvTimeoutError::Timeout) => continue,
                        Err(RecvTimeoutError::Disconnected) => {
                            stream_done = Some(Err("ai_stream_worker_disconnected".to_string()));
                        }
                    }
                }

                // 2b. Coalesce only while the steps array is still open.
                let cushion_window_ms = if dispatched_steps_this_round == 0 {
                    24
                } else {
                    130
                };
                if !pending_raw_steps.is_empty() && !steps_closed && stream_done.is_none() {
                    let cushion_deadline =
                        Instant::now() + Duration::from_millis(cushion_window_ms);
                    while !steps_closed && stream_done.is_none() {
                        let now = Instant::now();
                        if !goal_fence.is_live() {
                            break;
                        }
                        // Prefer a buffered closure even after reaching four steps;
                        // never wait for one once the open-stream batch is ready.
                        let event = match rx.try_recv() {
                            Ok(event) => Ok(event),
                            Err(_) if pending_raw_steps.len() >= 4 || now >= cushion_deadline => {
                                break;
                            }
                            Err(_) => rx.recv_timeout(
                                (cushion_deadline - now).min(Duration::from_millis(25)),
                            ),
                        };
                        match event {
                            Ok(StreamPlanEvent::EarlyReply(rt)) => {
                                handle_early_reply(
                                    rt,
                                    dispatched_steps_this_round > 0,
                                    &mut deferred_early_reply,
                                );
                            }
                            Ok(StreamPlanEvent::Steps(steps)) => pending_raw_steps.extend(steps),
                            Ok(StreamPlanEvent::StepsClosed(steps)) => {
                                pending_raw_steps.extend(steps);
                                steps_closed = true;
                            }
                            Ok(StreamPlanEvent::Done(done_res)) => {
                                stream_done = Some(done_res);
                                break;
                            }
                            Err(RecvTimeoutError::Timeout) => {}
                            Err(RecvTimeoutError::Disconnected) => break,
                        }
                    }
                }

                // 3. Dispatch ready streamed steps IMMEDIATELY while remaining tokens continue streaming!
                if !pending_raw_steps.is_empty() {
                    if remaining_actions == 0 {
                        final_goal_status = "continue".to_string();
                        round_interrupted_terminal = true;
                        break;
                    }
                    let micro_cap = if dispatched_steps_this_round == 0
                        && !steps_closed
                        && stream_done.is_none()
                    {
                        4
                    } else {
                        16
                    }
                    .min(remaining_actions);
                    let mut raw_chunk = Vec::with_capacity(micro_cap);
                    while raw_chunk.len() < micro_cap {
                        let Some(st) = pending_raw_steps.pop_front() else {
                            break;
                        };
                        raw_chunk.push(st);
                    }

                    let raw_chunk = Value::Array(raw_chunk);
                    let mut refresh_attempts = 0;
                    let validate = if dispatched_steps_this_round == 0 {
                        sanitize_and_validate_steps
                    } else {
                        validate_followup_steps
                    };
                    let validation = loop {
                        let result = validate(
                            &raw_chunk,
                            &capabilities,
                            &frozen_scope,
                            &cur_context,
                            micro_cap,
                        );
                        if dispatched_steps_this_round == 0
                            || refresh_attempts == 3
                            || !result
                                .as_ref()
                                .is_err_and(|e| e.starts_with("step_0_not_ready:"))
                        {
                            break result;
                        }
                        refresh_attempts += 1;
                        std::thread::sleep(Duration::from_millis(15));
                        if !goal_fence.is_live() {
                            break result;
                        }
                        if let Ok(fresh) =
                            endpoint.call_core("context.pull", Some(&g2a_sid), json!({}))
                        {
                            let fresh_epoch = fresh["epoch"].as_u64().unwrap_or(0);
                            if fresh_epoch > goal_epoch {
                                self.update_session_progress(&arc_s, my_gen, &fresh, None, &[]);
                                break result;
                            }
                            if fresh_epoch == goal_epoch
                                && fresh["rev"].as_u64() >= cur_context["rev"].as_u64()
                            {
                                merge_goal_matched_cold_slices(
                                    &mut goal_matched_cold_slices,
                                    &fresh,
                                    goal_epoch,
                                );
                                cur_context = fresh;
                            }
                        }
                    };
                    if !goal_fence.is_live() {
                        final_goal_status = "superseded".to_string();
                        round_interrupted_terminal = true;
                        break;
                    }
                    let validated_chunk = match validation {
                        Ok(v) if !v.is_empty() => v,
                        Ok(_) => continue,
                        Err(val_err) => {
                            if was_prestarted && dispatched_steps_this_round == 0 {
                                // Speculative pre-started stream saw stale active_methods grants; cleanly re-stream on fresh context!
                                next_tempo = ThinkingTempo::FastIntuition;
                                runtime_feedback = None;
                                round_interrupted_replan = true;
                                break;
                            }
                            consecutive_stalls += 1;
                            next_tempo = ThinkingTempo::DeepReflect;
                            runtime_feedback = Some(format!(
                                "步骤在当前上下文校验未通过（{val_err}），请核对 TRUSTED_ACTIVE_GRANTS 与 params_schema 重新规划！"
                            ));
                            round_interrupted_replan = true;
                            break;
                        }
                    };

                    let before_evidence = goal_evidence(
                        &arc_s,
                        &cur_context,
                        &goal_matched_cold_slices,
                        &queried_cold_slices,
                        diagnostic_observations,
                    );
                    if goal_progress.repeats_stall(
                        &cur_context["state_brief"],
                        &validated_chunk[0],
                        &before_evidence,
                    ) {
                        final_goal_status = "blocked".to_string();
                        stalled_goal_reply = Some("这一步在相同条件下已无法推进，我先停下。");
                        round_interrupted_terminal = true;
                        break;
                    }

                    // Anti-oscillation check on first step of the round
                    let chunk_step0_fp = format!(
                        "{}|{}|{}|{}",
                        cur_context["state_brief"],
                        validated_chunk[0].method_id,
                        validated_chunk[0].actor,
                        validated_chunk[0].args
                    );
                    if dispatched_steps_this_round == 0
                        && failed_fingerprints.contains(&chunk_step0_fp)
                    {
                        repeat_failures += 1;
                        if repeat_failures >= 2 {
                            final_goal_status = "blocked".to_string();
                            round_interrupted_terminal = true;
                            break;
                        }
                        consecutive_stalls += 1;
                        next_tempo = ThinkingTempo::DeepReflect;
                        runtime_feedback = Some(
                            "该步骤在相同 state_brief 下已失败，请根据回执和当前授权重新规划。"
                                .to_string(),
                        );
                        round_interrupted_replan = true;
                        break;
                    }

                    let chunk_queue_steps: Vec<Value> = validated_chunk
                        .iter()
                        .enumerate()
                        .map(|(i, st)| st.to_queue_step(i))
                        .collect();

                    // Pre-launch Round `round + 1` SSE stream concurrently if this is the final tail chunk (>= 4 steps)
                    // of a `"continue"` round, hiding Round `round + 1`'s TTFT behind the physical animation!
                    if pending_raw_steps.is_empty()
                        && prestarted_stream_rx.is_none()
                        && gear2_slot.lock().ok().is_none_or(|g| g.is_none())
                        && chunk_queue_steps.len() >= 3
                        && round < max_rounds
                        && remaining_actions > chunk_queue_steps.len()
                        && extract_allowed_timeline_tags(&cur_context).is_empty()
                    {
                        if let Some(Ok(ref fin_p)) = stream_done {
                            if fin_p.goal_status == "continue" && fin_p.context_queries.is_empty() {
                                let la_recalled = self.compose_epoch_memories_ranked(
                                    &arc_s,
                                    &namespace,
                                    goal_epoch,
                                    &cur_context,
                                    &prior_command_outcomes,
                                    &goal_memory_ids,
                                    planner_command.as_deref(),
                                    MemoryRanking::Continue(&goal_ranks),
                                );
                                let la_live_ai = self.current_ai_config();
                                let la_outcomes: Vec<Value> = goal_outcomes
                                    .iter()
                                    .rev()
                                    .take(32)
                                    .cloned()
                                    .collect::<Vec<_>>()
                                    .into_iter()
                                    .rev()
                                    .collect();
                                let la_view = ActiveGoalPromptView {
                                    goal_id: goal_id.clone(),
                                    objective: objective.clone(),
                                    round: round + 1,
                                    max_rounds,
                                    max_plan_steps,
                                    remaining_actions: remaining_actions
                                        .saturating_sub(chunk_queue_steps.len()),
                                    tempo: ThinkingTempo::FastIntuition,
                                    consecutive_stalls: 0,
                                    plan_summary: fin_p.plan_summary.clone(),
                                    runtime_feedback: Some(
                                        "前一批步骤尚未确认，请仅提出前置条件已经成立的后续步骤。"
                                            .to_string(),
                                    ),
                                    in_flight_steps: chunk_queue_steps.clone(),
                                    queried_cold_slices: if queried_cold_slices.is_empty() {
                                        None
                                    } else {
                                        Some(queried_cold_slices.clone())
                                    },
                                };
                                let (la_rx, _) = spawn_live_plan_stream(
                                    Arc::clone(&self.store),
                                    Arc::clone(&self.endpoint_negotiation),
                                    tenant_id.clone(),
                                    Arc::clone(&shared_usage),
                                    planner_mode.clone(),
                                    la_live_ai,
                                    ai_override.clone(),
                                    capabilities.clone(),
                                    frozen_scope.clone(),
                                    goal_prompt_context(&cur_context, &goal_matched_cold_slices),
                                    la_view,
                                    planner_command.clone(),
                                    la_recalled,
                                    la_outcomes,
                                    false,
                                    None,
                                );
                                prestarted_stream_rx = Some(la_rx);
                            }
                        }
                    }

                    let qid = format!("Q-{}", &id().map_err(|e| e.to_string())?[..12]);
                    let intent_label = if !last_intent_summary.is_empty() {
                        last_intent_summary.clone()
                    } else {
                        objective.chars().take(120).collect()
                    };
                    let queue_payload = json!({
                        "queue_id": qid,
                        "epoch": cur_context["epoch"].as_i64().unwrap_or(1),
                        "based_on_rev": cur_context["rev"].as_i64().unwrap_or(0),
                        "trigger": trigger,
                        "supersedes": round == 1 && dispatched_steps_this_round == 0 && trigger == "player_command",
                        "intent_summary": intent_label,
                        "steps": chunk_queue_steps,
                    });
                    if !goal_fence.set_queue(qid.clone()) {
                        final_goal_status = "superseded".to_string();
                        round_interrupted_terminal = true;
                        break;
                    }
                    last_queue_id = Some(qid.clone());
                    // StepsClosed can end the wait with its same-chunk reply still buffered.
                    // Drain without waiting before the blocking submission.
                    while steps_closed && stream_done.is_none() {
                        match rx.try_recv() {
                            Ok(StreamPlanEvent::EarlyReply(rt)) => deferred_early_reply = Some(rt),
                            Ok(
                                StreamPlanEvent::Steps(steps) | StreamPlanEvent::StepsClosed(steps),
                            ) => {
                                pending_raw_steps.extend(steps);
                            }
                            Ok(StreamPlanEvent::Done(done_res)) => stream_done = Some(done_res),
                            Err(_) => break,
                        }
                    }
                    if let Some(rt) = deferred_early_reply.take() {
                        handle_early_reply(rt, true, &mut deferred_early_reply);
                    }
                    let receipt =
                        endpoint.call_core("queue.submit", Some(&g2a_sid), queue_payload.clone());
                    let cancelled = receipt
                        .as_ref()
                        .is_ok_and(|r| r["queue_state"] == "cancelled");
                    if !goal_fence.settle_queue(cancelled) {
                        if cancelled {
                            last_queue_state = Some("cancelled".to_string());
                            all_submitted_steps.extend(chunk_queue_steps);
                            if let Ok(receipt) = receipt {
                                if let Some(receipts) = receipt["step_receipts"].as_array() {
                                    all_step_receipts.extend(receipts.iter().cloned());
                                }
                            }
                        }
                        final_goal_status = "superseded".to_string();
                        round_interrupted_terminal = true;
                        break;
                    }
                    match receipt {
                        Ok(receipt) => {
                            let qstate = receipt["queue_state"]
                                .as_str()
                                .unwrap_or("submitted")
                                .to_string();
                            let pre_brief = cur_context["state_brief"].clone();
                            let pre_rev = cur_context["rev"].as_u64();
                            let mut has_fresh_settlement = false;
                            if let Some(latest_ctx) =
                                receipt.get("latest_context").filter(|v| v.is_object())
                            {
                                if latest_ctx["epoch"].as_u64().unwrap_or(0) != goal_epoch {
                                    self.update_session_progress(
                                        &arc_s,
                                        my_gen,
                                        latest_ctx,
                                        None,
                                        &[],
                                    );
                                    final_goal_status = "superseded".to_string();
                                    round_interrupted_terminal = true;
                                    break;
                                }
                                has_fresh_settlement = pre_rev.is_some()
                                    && latest_ctx["rev"]
                                        .as_u64()
                                        .is_some_and(|rev| Some(rev) >= pre_rev);
                                merge_goal_matched_cold_slices(
                                    &mut goal_matched_cold_slices,
                                    latest_ctx,
                                    goal_epoch,
                                );
                                cur_context = latest_ctx.clone();
                            }

                            let mut chunk_outcomes = Vec::new();
                            let mut had_step_failure = false;
                            let complete_chunk_receipts =
                                receipt["step_receipts"].as_array().is_some_and(|receipts| {
                                    has_complete_receipts(receipts, &validated_chunk)
                                });
                            round_has_complete_receipts &= complete_chunk_receipts;
                            let active_tls = extract_allowed_timeline_tags(&cur_context);
                            if let Some(sr_arr) = receipt["step_receipts"].as_array() {
                                for sr in sr_arr {
                                    let sidx = sr["step_index"].as_u64().unwrap_or(0) as usize;
                                    let step_args = validated_chunk
                                        .get(sidx)
                                        .map(|st| st.args.clone())
                                        .unwrap_or_else(|| json!({}));
                                    let eff = &sr["effect_summary"];
                                    if step_receipt_failed(sr) {
                                        had_step_failure = true;
                                        if sidx == 0 {
                                            failed_fingerprints.insert(format!(
                                                "{}|{}|{}|{}",
                                                pre_brief,
                                                sr["method_id"].as_str().unwrap_or(""),
                                                sr["actor"].as_str().unwrap_or(""),
                                                step_args
                                            ));
                                        }
                                    }
                                    let enriched = json!({
                                        "round": round,
                                        "queue_id": qid,
                                        "step_index": sidx,
                                        "method_id": sr["method_id"],
                                        "actor": sr["actor"],
                                        "args": step_args,
                                        "state": sr["state"],
                                        "effect_summary": sr["effect_summary"],
                                        "failure_reason": sr["failure_reason"],
                                    });
                                    if let Some(primary_tl) = active_tls.first() {
                                        if sr["state"].as_str() == Some("succeeded")
                                            && eff.is_object()
                                            && !eff.as_object().is_some_and(|obj| obj.is_empty())
                                        {
                                            let persisted = json!({
                                                "observed_outcome": {
                                                    "m": sr["method_id"],
                                                    "args": enriched["args"],
                                                    "eff": eff,
                                                }
                                            })
                                            .to_string();
                                            if persisted.len() <= 380 {
                                                if let Ok(Some(row_id)) =
                                                    self.store.append_memory_with_id(
                                                        &namespace, &tenant_id, &player_id,
                                                        &slot_id, goal_epoch, primary_tl,
                                                        "outcome", &persisted,
                                                    )
                                                {
                                                    goal_memory_ids.insert(row_id);
                                                }
                                            }
                                        }
                                    }
                                    chunk_outcomes.push(enriched);
                                    all_step_receipts.push(sr.clone());
                                }
                            }

                            if complete_chunk_receipts
                                && has_fresh_settlement
                                && pre_brief == cur_context["state_brief"]
                                && chunk_outcomes.iter().any(|outcome| {
                                    informative_receipt(outcome)
                                        && !goal_outcomes.iter().any(|prior| {
                                            prior["method_id"] == outcome["method_id"]
                                                && prior["actor"] == outcome["actor"]
                                                && prior["args"] == outcome["args"]
                                                && prior["effect_summary"]
                                                    == outcome["effect_summary"]
                                        })
                                })
                            {
                                diagnostic_observations += 1;
                            }
                            goal_outcomes.extend(chunk_outcomes.iter().cloned());
                            all_submitted_steps.extend(chunk_queue_steps.iter().cloned());
                            remaining_actions =
                                remaining_actions.saturating_sub(chunk_queue_steps.len());
                            dispatched_steps_this_round += chunk_queue_steps.len();
                            last_queue_state = Some(qstate.clone());
                            last_round_base_rev = cur_context["rev"].as_u64().unwrap_or(0);
                            self.update_session_progress(
                                &arc_s,
                                my_gen,
                                &cur_context,
                                None,
                                &chunk_outcomes,
                            );

                            if had_step_failure || matches!(qstate.as_str(), "failed" | "aborted") {
                                // Mid-stream real-time brake! Drop remaining buffered steps and replan immediately!
                                consecutive_stalls += 1;
                                prestarted_stream_rx = None;
                                next_tempo = ThinkingTempo::DeepReflect;
                                runtime_feedback = Some(
                                    "前一批步骤未成功，请检查 recent_step_outcomes 和当前 state_brief 后再规划。".to_string(),
                                );
                                round_interrupted_replan = true;
                                break;
                            }

                            if qstate != "completed" {
                                prestarted_stream_rx = None;
                                final_goal_status = "blocked".to_string();
                                round_interrupted_terminal = true;
                                break;
                            }

                            if has_fresh_settlement && complete_chunk_receipts {
                                let after_evidence = goal_evidence(
                                    &arc_s,
                                    &cur_context,
                                    &goal_matched_cold_slices,
                                    &queried_cold_slices,
                                    diagnostic_observations,
                                );
                                if let Some(feedback) = goal_progress.record_settlement(
                                    pre_brief,
                                    &validated_chunk[0],
                                    &cur_context["state_brief"],
                                    before_evidence,
                                    &after_evidence,
                                    chunk_outcomes
                                        .iter()
                                        .any(|outcome| soft_blocked(&outcome["effect_summary"])),
                                ) {
                                    consecutive_stalls += 1;
                                    prestarted_stream_rx = None;
                                    next_tempo = ThinkingTempo::DeepReflect;
                                    runtime_feedback = Some(feedback.to_owned());
                                    if round < max_rounds {
                                        round_interrupted_replan = true;
                                    } else {
                                        final_goal_status = "blocked".to_string();
                                        stalled_goal_reply = Some(feedback);
                                        round_interrupted_terminal = true;
                                    }
                                    break;
                                }
                            }

                            consecutive_stalls = 0;
                        }
                        Err(err_obj) => {
                            prestarted_stream_rx = None;
                            if err_obj["code"].as_str() == Some("stale_context")
                                && err_obj["fresh_context"].is_object()
                            {
                                cur_context = err_obj["fresh_context"].clone();
                                merge_goal_matched_cold_slices(
                                    &mut goal_matched_cold_slices,
                                    &cur_context,
                                    goal_epoch,
                                );
                                last_round_base_rev = cur_context["rev"].as_u64().unwrap_or(0);
                                next_tempo = ThinkingTempo::FastIntuition;
                                runtime_feedback = Some(
                                    "上下文已更新，请按最新 state_brief 重新规划。".to_string(),
                                );
                                round_interrupted_replan = true;
                                break;
                            }
                            let pending_confirm =
                                if err_obj["code"].as_str() == Some("confirmation_required") {
                                    last_queue_state = Some("awaiting_confirmation".to_string());
                                    final_goal_status = "continue".to_string();
                                    Some(queue_payload)
                                } else {
                                    last_queue_state = Some(format!(
                                        "rejected:{}",
                                        err_obj["code"].as_str().unwrap_or("error")
                                    ));
                                    final_goal_status = "blocked".to_string();
                                    None
                                };
                            self.update_session_progress(
                                &arc_s,
                                my_gen,
                                &cur_context,
                                pending_confirm,
                                &[],
                            );
                            round_interrupted_terminal = true;
                            break;
                        }
                    }
                }

                if pending_raw_steps.is_empty() && stream_done.is_some() {
                    break;
                }
            }

            prev_round_dispatched_steps = dispatched_steps_this_round;
            if !goal_fence.is_live() {
                final_goal_status = "superseded".to_string();
                break;
            }
            if round_interrupted_terminal {
                break;
            }
            if round_interrupted_replan {
                prestarted_stream_rx = None;
                idle_rounds = 0;
                continue;
            }

            // Harvest Gear-2 stream if Round 1 (OpeningImpulse) pre-launched it while steps were animating!
            if prestarted_stream_rx.is_none() {
                if let Ok(mut g2) = gear2_slot.lock() {
                    prestarted_stream_rx = g2.take();
                }
            }

            // Stream finished cleanly and all streamed steps of this round settled without friction!
            let plan = match stream_done.unwrap_or_else(|| Err("ai_stream_incomplete".to_string()))
            {
                Ok(p) => p,
                Err(err) => {
                    prestarted_stream_rx = None;
                    if dispatched_steps_this_round > 0 && round < max_rounds {
                        // Partial streamed steps already made progress before stream glitch: continue cleanly!
                        next_tempo = ThinkingTempo::FastIntuition;
                        runtime_feedback = Some(
                            "前序流式动作已执行，请基于当前最新 state_brief 继续剩余步骤。"
                                .to_string(),
                        );
                        continue;
                    }
                    if !automatic_reaction && allow_chat && goal_fence.is_live() {
                        let short_e: String = err.chars().take(160).collect();
                        let msg = format!("⚠️ 后置 AI 推理请求失败：{short_e}");
                        let _ = self.deliver_chat(&endpoint, &g2a_sid, "player_only", &msg);
                    }
                    self.clear_goal_if_current(&arc_s, my_gen);
                    return Err(err);
                }
            };

            if goal_fence.is_live() {
                if let Some(note) = &plan.memory_note {
                    let active_tls = extract_allowed_timeline_tags(&cur_context);
                    let primary_tl = active_tls.first().map(String::as_str).unwrap_or("");
                    let _ = self.store.append_memory_for_epoch_and_timeline(
                        &namespace, &tenant_id, &player_id, &slot_id, goal_epoch, primary_tl,
                        "episodic", note,
                    );
                }
            }

            plan_summary = plan.plan_summary.clone();
            last_intent_summary = plan.intent_summary.clone();
            let is_silent_intermediate_round = dispatched_steps_this_round == 0
                && plan.steps.is_empty()
                && plan.goal_status == "continue"
                && round < max_rounds
                && (!plan.context_queries.is_empty()
                    || round_tempo == ThinkingTempo::OpeningImpulse);
            let suppress_confirmation = (round_tempo == ThinkingTempo::VerifyOnly
                || (round_tempo == ThinkingTempo::DeepReflect && consecutive_stalls > 0))
                && plan.steps.is_empty()
                && plan.goal_status == "completed"
                && chat_deliveries.suppress_confirmation();
            if let Some(txt) = plan.reply_text.as_deref() {
                if is_silent_intermediate_round {
                    if allow_chat {
                        fallback_intermediate_reply =
                            Some((txt.to_string(), plan.audience.clone()));
                    }
                } else if !suppress_confirmation {
                    last_reply_text = Some(txt.to_string());
                    if allow_chat
                        && !early_chat_sent_this_round
                        && last_delivered_chat.as_deref() != Some(txt)
                    {
                        if let Some(h) = self.spawn_deliver_chat(
                            &goal_fence,
                            &endpoint,
                            &g2a_sid,
                            &plan.audience,
                            txt,
                        ) {
                            chat_deliveries.track(txt, h);
                            last_delivered_chat = Some(txt.to_string());
                        }
                    }
                }
            }

            // === SINGLE-ROUND BATCH `context.query` & ACT-WHILE-QUERYING (`边走边查`) ===
            if !plan.context_queries.is_empty() && round < max_rounds {
                let batch = query_round.take_or_run(&plan.context_queries);
                if goal_fence.is_live() && cur_context["epoch"].as_u64() == Some(goal_epoch) {
                    if batch.started {
                        prestarted_stream_rx = None;
                        let query_feedback = batch.feedback(dispatched_steps_this_round > 0);
                        merge_queried_cold_slices(
                            &mut queried_cold_slices,
                            &Value::Object(batch.slices),
                        );
                        if dispatched_steps_this_round > 0 {
                            act_while_querying_rounds += 1;
                            self.total_act_while_querying
                                .fetch_add(1, Ordering::Relaxed);
                            eprintln!(
                                "[mot-providerd] same_round_action_and_query round={} steps_executed={} slices_loaded={}",
                                round,
                                dispatched_steps_this_round,
                                queried_cold_slices.len()
                            );
                        }
                        self.update_session_progress(&arc_s, my_gen, &cur_context, None, &[]);
                        idle_rounds = 0;
                        repeat_failures = 0;
                        next_tempo = ThinkingTempo::FastIntuition;
                        runtime_feedback = Some(query_feedback);
                        continue;
                    } else if dispatched_steps_this_round == 0 && plan.goal_status == "continue" {
                        prestarted_stream_rx = None;
                        idle_rounds += 1;
                        if idle_rounds >= 2 {
                            final_goal_status = "blocked".to_string();
                            break;
                        }
                        next_tempo = ThinkingTempo::FastIntuition;
                        runtime_feedback = Some(
                            "该冷数据查询此前已执行或查询轮次预算已满，请勿重复发出 context_queries；请直接基于当前已获取的证据执行动作，若缺少必要前置条件无法达成目标请立即返回 goal_status='blocked' 并在 reply_text 向玩家说明具体原因！".to_string(),
                        );
                        continue;
                    }
                }
            }

            if dispatched_steps_this_round == 0 {
                self.update_session_progress(&arc_s, my_gen, &cur_context, None, &[]);
                if plan.goal_status == "completed" {
                    final_goal_status = "completed".to_string();
                    break;
                }
                if plan.goal_status == "blocked" {
                    final_goal_status = "blocked".to_string();
                    break;
                }
                if round_tempo == ThinkingTempo::OpeningImpulse {
                    (next_tempo, runtime_feedback) = opening_handoff(&plan);
                    continue;
                }
                idle_rounds += 1;
                if idle_rounds >= 2 {
                    final_goal_status = "blocked".to_string();
                    break;
                }
                next_tempo = ThinkingTempo::DeepReflect;
                runtime_feedback = Some(
                    "上一轮返回了 goal_status='continue' 但未提供任何步骤；若当前 state_brief 已 100% 完成玩家目标请返回 goal_status='completed' 且 steps=[]，否则请立即流式输出下一步骤。".to_string(),
                );
                continue;
            }

            idle_rounds = 0;
            repeat_failures = 0;

            if plan.goal_status == "completed" {
                if !round_needs_post_verify(
                    &plan,
                    dispatched_steps_this_round,
                    &all_step_receipts[round_receipt_start..],
                    round_has_complete_receipts,
                    &round_start_brief,
                    &cur_context["state_brief"],
                ) {
                    final_goal_status = "completed".to_string();
                    break;
                }
                next_tempo = ThinkingTempo::VerifyOnly;
                runtime_feedback = Some(
                    "上一批流式动作已全部落地。请极速核验当前 state_brief 是否已 100% 达成 active_goal.objective：若已达成请返回 reply_text=null, steps=[], goal_status='completed'；若仍有未完成部分请立即流式输出剩余步骤！".to_string(),
                );
            } else if plan.goal_status == "blocked" {
                final_goal_status = "blocked".to_string();
                break;
            } else {
                next_tempo = ThinkingTempo::FastIntuition;
                runtime_feedback = Some(
                    "上一批流式动作顺利推进！请继续基于当前最新 state_brief 流式输出下一批动作直至目标达成。".to_string(),
                );
            }
        }

        // A scheduled send is not proof of delivery. Await its result before falling back.
        chat_deliveries.finish();
        if let Some(text) = stalled_goal_reply {
            last_reply_text = Some(text.to_owned());
            if allow_chat {
                if let Some(worker) =
                    self.spawn_deliver_chat(&goal_fence, &endpoint, &g2a_sid, "player_only", text)
                {
                    chat_deliveries.track(text, worker);
                    chat_deliveries.finish();
                }
            }
        } else if allow_chat && chat_deliveries.delivered_reply.is_none() && goal_fence.is_live() {
            if let Some((text, audience)) = fallback_intermediate_reply {
                if let Some(h) =
                    self.spawn_deliver_chat(&goal_fence, &endpoint, &g2a_sid, &audience, &text)
                {
                    chat_deliveries.track(&text, h);
                    chat_deliveries.finish();
                    if chat_deliveries.delivered_reply.is_some() {
                        last_reply_text = Some(text);
                    }
                }
            }
        }
        if !goal_fence.is_live() {
            final_goal_status = "superseded".to_string();
            last_reply_text = None;
        }
        if trigger == "player_command" {
            if let Some(reply) = chat_deliveries.delivered_reply.as_deref() {
                if let Ok(mut s) = arc_s.lock() {
                    s.commit_dialogue(
                        my_gen,
                        goal_epoch,
                        dialogue_reset,
                        &objective,
                        &final_goal_status,
                        reply,
                    );
                }
            }
        }

        let aggregate_usage = shared_usage.lock().map(|u| u.clone()).unwrap_or_default();

        if rounds_executed > 0 {
            last_activity_seq = self.record_goal_activity(
                &arc_s,
                &trigger,
                &last_intent_summary,
                &final_goal_status,
                last_queue_id.clone(),
                last_queue_state.clone(),
                last_reply_text.clone(),
                all_submitted_steps.len(),
                &aggregate_usage,
            )?;
        }

        self.clear_goal_if_current(&arc_s, my_gen);

        Ok(json!({
            "provider_session_id": psid,
            "g2a_session_id": g2a_sid,
            "goal_id": goal_id,
            "rounds_executed": rounds_executed,
            "activity_seq": last_activity_seq,
            "trigger": trigger,
            "intent_summary": last_intent_summary,
            "plan_summary": plan_summary,
            "goal_status": final_goal_status,
            "reply_text": last_reply_text,
            "steps": all_submitted_steps,
            "queue_id": last_queue_id,
            "queue_state": last_queue_state,
            "step_receipts": all_step_receipts,
            "chat_delivered": chat_deliveries.any_delivered,
            "context_query_batches": query_budget.lock().unwrap().batches,
            "act_while_querying_rounds": act_while_querying_rounds,
            "usage": aggregate_usage.to_json(),
        }))
    }

    fn clear_goal_if_current(&self, arc_s: &Arc<Mutex<ProviderSession>>, expected_gen: u64) {
        if let Ok(mut s) = arc_s.lock() {
            if s.goal_generation == expected_gen {
                s.active_goal_objective = None;
                s.active_goal_round = 0;
                s.active_goal_queue_id = None;
            }
        }
    }

    fn spawn_deliver_chat(
        &self,
        fence: &GoalFence<'_>,
        endpoint: &CoreEndpoint,
        g2a_sid: &str,
        audience: &str,
        text: &str,
    ) -> Option<std::thread::JoinHandle<bool>> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return None;
        }
        let raw_id = id().ok()?;
        let msg_id = format!("msg-{}", &raw_id[..12]);
        let chat_payload = json!({
            "message_id": msg_id,
            "audience": audience,
            "text": trimmed,
            "provenance": format!("ai_companion:{}", self.config.provider_id),
        });
        let ep = endpoint.clone();
        let sid = g2a_sid.to_string();
        Some(fence.fenced_send(move || ep.call_core("chat.send", Some(&sid), chat_payload).is_ok()))
    }

    fn deliver_chat(
        &self,
        endpoint: &CoreEndpoint,
        g2a_sid: &str,
        audience: &str,
        text: &str,
    ) -> bool {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return false;
        }
        let Ok(raw_id) = id() else {
            return false;
        };
        let msg_id = format!("msg-{}", &raw_id[..12]);
        let chat_payload = json!({
            "message_id": msg_id,
            "audience": audience,
            "text": trimmed,
            "provenance": format!("ai_companion:{}", self.config.provider_id),
        });
        endpoint
            .call_core("chat.send", Some(g2a_sid), chat_payload)
            .is_ok()
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    fn compose_epoch_memories(
        &self,
        arc_s: &Arc<Mutex<ProviderSession>>,
        namespace: &str,
        epoch: u64,
        cur_context: &Value,
        prior_command_outcomes: &[Value],
        goal_memory_ids: &HashSet<i64>,
        memory_query: Option<&str>,
    ) -> Vec<String> {
        self.compose_epoch_memories_ranked(
            arc_s,
            namespace,
            epoch,
            cur_context,
            prior_command_outcomes,
            goal_memory_ids,
            memory_query,
            MemoryRanking::Local,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn compose_epoch_memories_ranked(
        &self,
        arc_s: &Arc<Mutex<ProviderSession>>,
        namespace: &str,
        epoch: u64,
        cur_context: &Value,
        prior_command_outcomes: &[Value],
        goal_memory_ids: &HashSet<i64>,
        memory_query: Option<&str>,
        ranking: MemoryRanking<'_, '_>,
    ) -> Vec<String> {
        let timelines = extract_allowed_timeline_tags(cur_context);
        let (candidates, refreshes) = memory_refresh::split(self.store.recall_excluding_outcomes(
            namespace,
            epoch,
            &timelines,
            MEMORY_HISTORY_LIMIT,
            Some(goal_memory_ids),
        ));
        // Only current projected state can ground references; never assistant
        // prose, older context, or a hidden state field. It stays local.
        let state_query = memory_input::state_query(cur_context);
        let mut out = match memory_query {
            Some(command) => {
                memory_recall::select_ranked(candidates, command, &state_query, ranking)
            }
            None => {
                memory_recall::select_ranked(candidates, &state_query, "", MemoryRanking::Local)
            }
        };
        let mut hot_refreshes = VecDeque::new();
        if let Ok(s) = arc_s.lock() {
            if epoch == 0 || s.memory_epoch == 0 || s.memory_epoch == epoch {
                for obs in s.epoch_observations.iter().rev().take(20).rev() {
                    let serialized = obs.to_string();
                    if !out.contains(&serialized) {
                        out.push(serialized);
                    }
                }
                if let Some(dialogue) = s.recall_dialogue(epoch) {
                    out.push(dialogue);
                }
                if memory_query.is_some() && s.memory_epoch == epoch {
                    hot_refreshes.clone_from(&s.epoch_refreshes);
                }
            }
        }
        if let Some(command) = memory_query {
            out.extend(memory_refresh::select(
                hot_refreshes
                    .into_iter()
                    .rev()
                    .chain(refreshes.into_iter().rev()),
                command,
            ));
        }
        for po in prior_command_outcomes.iter().rev().take(24).rev() {
            out.push(
                json!({
                    "prior_command_step": {
                        "m": po["method_id"],
                        "args": po["args"],
                        "st": po["state"],
                        "eff": po["effect_summary"],
                    }
                })
                .to_string(),
            );
        }
        out
    }

    fn capture_passive_observation(&self, s: &mut ProviderSession, ctx: &Value) {
        let Some(prev) = &s.latest_context else {
            return;
        };
        let timelines = extract_allowed_timeline_tags(ctx);
        let timeline = timelines.first().map(String::as_str);
        let discoveries =
            record_passive_epistemic_delta(&mut s.epoch_observations, &prev.value, ctx, timeline);
        let previous_timelines = extract_allowed_timeline_tags(&prev.value);
        let refreshes = if previous_timelines.first() == timelines.first() {
            record_entity_refresh(&mut s.epoch_refreshes, &prev.value, ctx, timeline)
        } else {
            0 // The same identifier on another timeline is not a field update.
        };
        s.epoch_observation_count += (discoveries + refreshes) as u64;
        let epoch = ctx["epoch"].as_u64().unwrap_or(0);
        // Never persist untagged observations as epoch zero, which would make
        // them globally visible to later epochs in this namespace.
        if epoch != 0 || timeline.is_some() {
            for (kind, buffer, count) in [
                ("passive", &s.epoch_observations, discoveries),
                ("entity_refresh", &s.epoch_refreshes, refreshes),
            ] {
                for obs in buffer.iter().rev().take(count).rev() {
                    if let Err(error) = self.store.append_memory_for_epoch_and_timeline(
                        &s.namespace,
                        &s.tenant_id,
                        &s.player_id,
                        &s.slot_id,
                        epoch,
                        timeline.unwrap_or_default(),
                        kind,
                        &obs.to_string(),
                    ) {
                        // The observation remains available in the session buffer.
                        eprintln!("[mot-providerd] provider_passive_memory_write_failed: {error}");
                    }
                }
            }
        }
    }

    fn update_session_progress(
        &self,
        arc_s: &Arc<Mutex<ProviderSession>>,
        expected_gen: u64,
        latest_ctx: &Value,
        pending_confirm: Option<Value>,
        new_outcomes: &[Value],
    ) {
        if let Ok(mut s) = arc_s.lock() {
            if s.state != "active" || s.goal_generation != expected_gen {
                return;
            }
            let new_ep = latest_ctx["epoch"].as_u64().unwrap_or(0);
            let new_rev = latest_ctx["rev"].as_u64().unwrap_or(0);
            let prev_ep = s
                .context()
                .and_then(|c| c["epoch"].as_u64())
                .unwrap_or(s.last_known_epoch.max(s.memory_epoch));
            let prev_rev = s
                .context()
                .and_then(|c| c["rev"].as_u64())
                .unwrap_or(s.last_known_rev);

            // Never allow a late-finishing worker from an older epoch to roll session state backward!
            if new_ep != 0 && (new_ep < s.memory_epoch || (prev_ep != 0 && new_ep < prev_ep)) {
                return;
            }
            if new_ep != 0 && prev_ep != 0 && new_ep > prev_ep {
                s.clear_epoch_memory();
            }
            if new_ep > s.memory_epoch {
                s.memory_epoch = new_ep;
            }

            let is_newer_ctx = s.latest_context.is_none()
                || (new_ep > prev_ep)
                || (new_ep == prev_ep && new_rev >= prev_rev);
            if is_newer_ctx {
                if new_ep == prev_ep {
                    self.capture_passive_observation(&mut s, latest_ctx);
                }
                s.set_context(latest_ctx);
                s.context_evicted = false;
                s.last_known_epoch = new_ep;
                s.last_known_rev = new_rev;
            }
            s.last_active_ms = now_ms();
            s.updated_ms = now_ms();
            if let Some(pc) = pending_confirm {
                s.pending_confirmation_queue = Some(pc);
            }
            for item in new_outcomes {
                s.recent_outcomes.push_back(item.clone());
                while s.recent_outcomes.len() > 36 {
                    s.recent_outcomes.pop_front();
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record_goal_activity(
        &self,
        arc_s: &Arc<Mutex<ProviderSession>>,
        trigger: &str,
        intent_summary: &str,
        goal_status: &str,
        queue_id: Option<String>,
        queue_state: Option<String>,
        reply_text: Option<String>,
        steps_count: usize,
        goal_usage: &UsageMetrics,
    ) -> Result<u64, String> {
        let mut s = arc_s.lock().map_err(|_| "session_poisoned".to_string())?;
        s.updated_ms = now_ms();
        s.cumulative_usage.prompt_tokens += goal_usage.prompt_tokens;
        s.cumulative_usage.completion_tokens += goal_usage.completion_tokens;
        s.cumulative_usage.total_tokens += goal_usage.total_tokens;
        s.cumulative_usage.billable_calls += goal_usage.billable_calls;
        s.cumulative_usage.model = goal_usage.model.clone();
        s.cumulative_usage.planner = goal_usage.planner.clone();

        let seq = s.next_activity_seq;
        s.next_activity_seq += 1;
        let act = ActivityRecord {
            seq,
            timestamp_ms: now_ms(),
            trigger: trigger.to_string(),
            intent_summary: intent_summary.to_string(),
            goal_status: goal_status.to_string(),
            queue_id,
            queue_state,
            reply_text,
            steps_count,
            usage: goal_usage.clone(),
        };
        s.activities.push_back(act);
        while s.activities.len() > 128 {
            s.activities.pop_front();
        }
        Ok(seq)
    }

    pub fn handle_hub_event(self: &Arc<Self>, hub_id: &str, ev: Value) {
        let Some(g2a_sid) = ev["session_id"].as_str() else {
            return;
        };
        let psid = self
            .g2a_index
            .read()
            .ok()
            .and_then(|idx| idx.get(g2a_sid).cloned());
        let Some(provider_session_id) = psid else {
            return;
        };
        let Ok(arc_s) = self.lookup_session(&provider_session_id) else {
            return;
        };
        if !arc_s.lock().ok().is_some_and(|s| {
            matches!(&s.endpoint, CoreEndpoint::Relay { hub_id: expected, .. } if expected == hub_id)
        }) {
            return;
        }

        let event_name = ev["event"].as_str().unwrap_or("");
        match event_name {
            "session.closed" => {
                if let Ok(mut s) = arc_s.lock() {
                    s.state = "closed".to_string();
                    s.clear_epoch_memory();
                    interrupt_goal(&mut s);
                }
                if let Ok(mut map) = self.sessions.write() {
                    map.remove(&provider_session_id);
                }
                if let Ok(mut idx) = self.g2a_index.write() {
                    idx.remove(g2a_sid);
                }
            }
            "execution.stopped" | "queue.cancelled" => {
                if let Ok(mut s) = arc_s.lock() {
                    if s.state != "active"
                        || ev["payload"]["epoch"].as_u64().is_some_and(|epoch| {
                            epoch != 0 && s.memory_epoch != 0 && epoch != s.memory_epoch
                        })
                    {
                        return;
                    }
                    let stopped = event_name == "execution.stopped";
                    let qid = ev["payload"]["queue_id"].as_str();
                    let active_queue_matches = qid.is_some()
                        && (qid == s.active_goal_queue_id.as_deref()
                            || qid == s.confirmation_queue_id.as_deref());
                    let pending_matches = qid.is_some_and(|id| {
                        s.pending_confirmation_queue
                            .as_ref()
                            .is_some_and(|q| q["queue_id"] == id)
                    });
                    if stopped || active_queue_matches || pending_matches {
                        s.reaction.pause();
                    }
                    if stopped
                        || qid.is_some_and(|id| {
                            s.pending_confirmation_queue
                                .as_ref()
                                .is_some_and(|q| q["queue_id"] == id)
                        })
                    {
                        s.pending_confirmation_queue = None;
                    }
                    if (s.active_goal_round != 0
                        || s.active_goal_objective.is_some()
                        || s.confirmation_queue_id.is_some())
                        && (stopped || active_queue_matches)
                    {
                        interrupt_goal(&mut s);
                    }
                }
            }
            "queue.declined" => {
                if let Ok(mut s) = arc_s.lock() {
                    let qid = ev["payload"]["queue_id"].as_str();
                    if s.pending_confirmation_queue
                        .as_ref()
                        .and_then(|q| q["queue_id"].as_str())
                        == qid
                        && qid.is_some()
                    {
                        s.reaction.pause();
                        s.pending_confirmation_queue = None;
                    }
                }
            }
            "queue.confirmed" => {
                let pending = {
                    let Ok(mut s) = arc_s.lock() else {
                        return;
                    };
                    if s.state != "active" {
                        return;
                    }
                    let Some(q) = s.pending_confirmation_queue.clone() else {
                        return;
                    };
                    if ev["payload"]["queue_id"] != q["queue_id"] {
                        return;
                    }
                    let expected = json!({
                        "session_id": s.g2a_session_id,
                        "queue_id": q["queue_id"],
                        "steps": q["steps"],
                    });
                    let ok_digest = jcs::parse_strict_json(&expected.to_string())
                        .ok()
                        .and_then(|v| jcs::digest_sha256("g2a.confirm.v1", &v).ok())
                        .is_some_and(|d| {
                            ev["payload"]["queue_digest"].as_str() == Some(d.as_str())
                        });
                    if !ok_digest {
                        return;
                    }
                    s.pending_confirmation_queue = None;
                    s.reaction.invalidate();
                    s.active_goals_in_flight += 1;
                    s.confirmation_queue_id = q["queue_id"].as_str().map(str::to_owned);
                    Some((
                        s.endpoint.clone(),
                        s.g2a_session_id.clone(),
                        q,
                        s.goal_generation,
                        s.memory_epoch,
                    ))
                };
                if let Some((endpoint, sid, q, generation, epoch)) = pending {
                    let arc_s_confirm = Arc::clone(&arc_s);
                    let svc = Arc::clone(self);
                    std::thread::spawn(move || {
                        let _flight = ConfirmationFlightGuard {
                            arc_s: Arc::clone(&arc_s_confirm),
                            queue_id: q["queue_id"]
                                .as_str()
                                .expect("confirmed queue has an id")
                                .to_owned(),
                        };
                        let fence = GoalFence::new(&arc_s_confirm, generation, epoch);
                        if !fence.is_live() {
                            return;
                        }
                        if let Ok(receipt) = endpoint.call_core("queue.submit", Some(&sid), q) {
                            if fence.is_live() {
                                if let Some(latest) =
                                    receipt.get("latest_context").filter(|v| v.is_object())
                                {
                                    svc.update_session_progress(
                                        &arc_s_confirm,
                                        generation,
                                        latest,
                                        None,
                                        &[],
                                    );
                                }
                            }
                        }
                    });
                }
            }
            "context.push" => {
                self.handle_context_push(provider_session_id, arc_s, &ev);
            }
            _ => {}
        }
    }

    pub fn heartbeat_all(&self) {
        let list: Vec<Arc<Mutex<ProviderSession>>> = self
            .sessions
            .read()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();
        for arc_s in list {
            let target = {
                let Ok(s) = arc_s.lock() else {
                    continue;
                };
                if s.state != "active" {
                    continue;
                }
                (
                    s.provider_session_id.clone(),
                    s.g2a_session_id.clone(),
                    s.endpoint.clone(),
                )
            };
            if let Err(err) = target
                .2
                .call_core("session.heartbeat", Some(&target.1), json!({}))
            {
                if matches!(err["code"].as_str(), Some("revoked" | "not_found")) {
                    let _ = self.close_session(&target.0);
                }
            }
        }
        if self.config.idle_evict_ms > 0 {
            let _ = self.evict_idle_sessions(self.config.idle_evict_ms);
        }
    }

    fn lookup_session(
        &self,
        provider_session_id: &str,
    ) -> Result<Arc<Mutex<ProviderSession>>, String> {
        let map = self
            .sessions
            .read()
            .map_err(|_| "sessions_poisoned".to_string())?;
        map.get(provider_session_id)
            .cloned()
            .ok_or_else(|| "session_not_found".to_string())
    }
}

fn extract_allowed_timeline_tags(ctx: &Value) -> Vec<String> {
    ctx["allowed_timeline_tags"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn prompt_bounded_text(text: &str, max_bytes: usize) -> String {
    let mut budget = max_bytes;
    let mut end = 0;
    for (offset, ch) in text.char_indices() {
        let bytes = match ch {
            '"' | '\\' | '\n' | '\r' | '\t' | '\x08' | '\x0c' => 2,
            '\0'..='\u{1f}' => 6,
            _ => ch.len_utf8(),
        };
        if bytes > budget {
            break;
        }
        budget -= bytes;
        end = offset + ch.len_utf8();
    }
    text[..end].to_owned()
}

fn goal_evidence(
    session: &Arc<Mutex<ProviderSession>>,
    context: &Value,
    matched: &Map<String, Value>,
    queried: &Map<String, Value>,
    receipt_observations: u64,
) -> EvidenceSignature {
    EvidenceSignature {
        observation_count: session.lock().map_or(0, |s| s.epoch_observation_count)
            + receipt_observations,
        cold_entry_count: matched
            .values()
            .chain(queried.values())
            .filter_map(|slice| slice["entries"].as_array())
            .map(Vec::len)
            .sum(),
        active_methods: context["active_methods"].clone(),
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

fn step_receipt_failed(receipt: &Value) -> bool {
    matches!(
        receipt["state"].as_str(),
        Some("failed" | "cancelled" | "aborted")
    )
}

fn merge_context_query_reply(
    dest: &mut serde_json::Map<String, Value>,
    reply: &Value,
    slot_id: &str,
    epoch: u64,
) -> bool {
    if reply["slot_id"].as_str() != Some(slot_id) || reply["epoch"].as_u64() != Some(epoch) {
        return false;
    }
    if !reply["slices"]
        .as_object()
        .is_some_and(|slices| !slices.is_empty())
    {
        return false;
    }
    merge_queried_cold_slices(dest, &reply["slices"]);
    true
}

fn merge_goal_matched_cold_slices(dest: &mut Map<String, Value>, context: &Value, epoch: u64) {
    if context["epoch"].as_u64() == Some(epoch) {
        merge_queried_cold_slices(dest, &context["matched_cold_slices"]);
    }
}

fn goal_prompt_context(context: &Value, matched: &Map<String, Value>) -> Value {
    // Keep retained prefilter evidence in the goal's prompts, not in the shared session snapshot.
    let mut prompt_context = context.clone();
    if !matched.is_empty() && context["matched_cold_slices"].as_object() != Some(matched) {
        prompt_context["matched_cold_slices"] = Value::Object(matched.clone());
    }
    prompt_context
}

fn merge_queried_cold_slices(dest: &mut Map<String, Value>, incoming: &Value) {
    let Some(inc_map) = incoming.as_object() else {
        return;
    };
    for (slice_key, slice_val) in inc_map {
        if let Some(existing) = dest.get_mut(slice_key) {
            if let (Some(ex_entries), Some(inc_entries)) = (
                existing
                    .as_object_mut()
                    .and_then(|m| m.get_mut("entries"))
                    .and_then(Value::as_array_mut),
                slice_val["entries"].as_array(),
            ) {
                for item in inc_entries {
                    if !ex_entries.contains(item) && ex_entries.len() < 40 {
                        ex_entries.push(item.clone());
                    }
                }
                continue;
            }
        }
        dest.insert(slice_key.clone(), slice_val.clone());
    }
}

#[cfg(test)]
mod goal_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goal_prefilter_merges_same_epoch_only() {
        let mut matched = Map::new();
        let context = |epoch, entries| json!({"epoch": epoch, "matched_cold_slices": {"a": {"entries": entries}}});
        merge_goal_matched_cold_slices(&mut matched, &context(2, ["first", "shared"]), 2);
        merge_goal_matched_cold_slices(&mut matched, &context(2, ["shared", "second"]), 2);
        merge_goal_matched_cold_slices(&mut matched, &context(3, ["other", "epoch"]), 2);
        assert_eq!(
            matched["a"]["entries"],
            json!(["first", "shared", "second"])
        );
    }

    #[test]
    fn goal_lookup_retains_prefilter_and_zero_step_handoff_sends_only_one_reply() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::AtomicBool;

        for (lookup, with_step, deliberate, status, reply) in [
            (true, false, false, "completed", Some("Lookup complete.")),
            (
                true,
                false,
                false,
                "blocked",
                Some("Required information is unavailable."),
            ),
            (true, false, false, "completed", None),
            (
                false,
                false,
                false,
                "completed",
                Some("I'll take the confirmed action."),
            ),
            (false, false, true, "completed", Some("Resolved.")),
            (true, true, false, "completed", None),
        ] {
            let push_refresh = lookup && status == "blocked";
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let ai_url = format!("http://{}/v1", listener.local_addr().unwrap());
            let first_tail = if lookup {
                r#","goal_status":"continue","context_queries":[{"slice_keys":["reference"],"keywords":["entry"]}]}"#
            } else if deliberate {
                r#","goal_status":"continue","handoff":"deliberate"}"#
            } else {
                r#","goal_status":"continue"}"#
            };
            let second_steps = if lookup { json!([]) } else { json!([["#01"]]) };
            let second = format!(
                r#"{{"steps":{second_steps},"reply_text":{},"goal_status":"{status}"}}"#,
                json!(reply)
            );
            let second_round_started = Arc::new(AtomicBool::new(false));
            let planner_in_second_round = Arc::clone(&second_round_started);
            let planner = std::thread::spawn(move || {
                let draft = format!(
                    "The visible constraints leave only #01 for player with no arguments. {}",
                    "证".repeat(240)
                );
                let first_reply = if lookup { "I will check." } else { &draft };
                let first_reply = format!(r#","reply_text":{}"#, json!(first_reply));
                let first_chunks = if with_step {
                    // Out-of-order upstream fields: the reply must wait for a valid submission.
                    [
                        r#"{"reply_text":"Confirmed action.""#,
                        r##","steps":[["#01"]]"##,
                        first_tail,
                    ]
                } else {
                    [r#"{"steps":[]"#, first_reply.as_str(), first_tail]
                };
                for (round, chunks) in [&first_chunks[..], &[second.as_str()][..]]
                    .into_iter()
                    .enumerate()
                {
                    let deadline = Instant::now() + Duration::from_secs(5);
                    let mut stream = loop {
                        match listener.accept() {
                            Ok((stream, _)) => break stream,
                            Err(e)
                                if e.kind() == io::ErrorKind::WouldBlock
                                    && Instant::now() < deadline =>
                            {
                                std::thread::sleep(Duration::from_millis(5));
                            }
                            Err(e) => panic!("missing planner request: {e}"),
                        }
                    };
                    stream.set_nonblocking(false).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(3)))
                        .unwrap();
                    let mut reader = BufReader::new(&stream);
                    let mut line = String::new();
                    let mut length = 0;
                    loop {
                        line.clear();
                        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                        if line == "\r\n" {
                            break;
                        }
                        if let Some((key, value)) = line.split_once(':') {
                            if key.eq_ignore_ascii_case("content-length") {
                                length = value.trim().parse().unwrap();
                            }
                        }
                    }
                    let mut body = vec![0; length];
                    reader.read_exact(&mut body).unwrap();
                    if round == 1 {
                        let request: Value = serde_json::from_slice(&body).unwrap();
                        let prompt = request["messages"][1]["content"].as_str().unwrap();
                        let data = prompt.split_once("<UNTRUSTED_GAME_DATA>\n").unwrap().1;
                        let data: Value = serde_json::from_str(
                            data.split_once("\n</UNTRUSTED_GAME_DATA>").unwrap().0,
                        )
                        .unwrap();
                        let matched = &data["matched_cold_slices"];
                        assert_eq!(matched["reference"]["label"], "Retained label");
                        if lookup {
                            assert_eq!(
                                matched["reference"]["entries"],
                                json!([{"id": "entry", "detail": "unique"}, {"id": "retained"}])
                            );
                            assert!(matched.get("overlap").is_none());
                            assert_eq!(
                                data["queried_cold_slices"]["reference"]["entries"],
                                json!([{"id": "entry"}, {"id": "shared"}])
                            );
                        } else {
                            assert!(prompt.contains(if deliberate {
                                "MODE = REPLAN"
                            } else {
                                "MODE = CONTINUOUS"
                            }));
                            let feedback =
                                data["active_goal"]["runtime_feedback"].as_str().unwrap();
                            let draft_feedback = feedback
                                .strip_prefix("Unpublished opening draft (not sent to the player; verify against current context): ")
                                .unwrap();
                            assert_eq!(draft_feedback, draft.chars().take(240).collect::<String>());
                        }
                        assert_eq!(
                            data["state_brief"]["phase"],
                            if with_step || push_refresh { 2 } else { 1 }
                        );
                        planner_in_second_round.store(true, Ordering::Release);
                    }
                    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n").unwrap();
                    for text in chunks {
                        let event = json!({"choices":[{"delta":{"content":text}}]});
                        write!(stream, "data: {event}\n\n").unwrap();
                    }
                    stream.write_all(b"data: [DONE]\n\n").unwrap();
                }
            });
            let service = ProviderService::new(ProviderConfig {
                provider_id: "fixture".into(),
                provider_name: "Fixture".into(),
                listen_addr: "127.0.0.1:0".into(),
                api_key: String::new(),
                relay_token: String::new(),
                planner_mode: "llm".into(),
                db_path: ":memory:".into(),
                ai: None,
                pricing: Default::default(),
                heartbeat_interval_sec: 5,
                idle_evict_ms: 0,
            })
            .unwrap();
            let down = service.relay.subscribe_downlink("hub");
            let mut context = json!({
                "epoch": 2, "rev": 7, "state_brief": {"phase": 1},
                "active_methods": [{"method_id": "#01", "actor": "player", "readiness": "ready"}],
            });
            let mut refreshed = context.clone();
            refreshed["rev"] = json!(8);
            refreshed["state_brief"]["phase"] = json!(2);
            context["matched_cold_slices"] = json!({
                "reference": {"label": "Retained label", "entries": [
                    {"id": "entry"}, {"id": "entry", "detail": "unique"}, {"id": "retained"}
                ]},
                "overlap": {"entries": [{"id": "shared"}]}
            });
            let mut session = make_session("fixture", 0, now_ms());
            session.frozen_scope =
                json!({"allow_chat": true, "permitted_methods": {"#01": ["player"]}});
            session.capabilities = vec![json!({"method_id": "#01"})];
            session.ai_override = Some(AiEndpointConfig {
                base_url: ai_url,
                api_key: String::new(),
                model: "fixture".into(),
                timeout_ms: 5_000,
                request_profile: "minimal".into(),
                api_style: "chat_completions".into(),
            });
            session.endpoint = CoreEndpoint::Relay {
                hub_id: "hub".into(),
                core_token: String::new(),
                relay: Arc::clone(&service.relay),
            };
            let session = Arc::new(Mutex::new(session));
            service
                .sessions
                .write()
                .unwrap()
                .insert("fixture".into(), Arc::clone(&session));
            let worker = Arc::clone(&service);
            let goal = std::thread::spawn(move || {
                worker.invoke_session(
                    "fixture",
                    json!({
                        "context": context, "trigger": "proactive", "max_rounds": 2,
                    }),
                )
            });
            let deadline = Instant::now() + Duration::from_secs(12);
            let mut chats = Vec::new();
            let mut queries = 0;
            let mut pulls = 0;
            let mut queues = 0;
            let mut held_submission = None;
            let respond = |frame: &Value, result: Value| {
                service
                    .relay
                    .handle_uplink(
                        "hub",
                        json!({
                            "kind": "reply", "tunnel_req_id": frame["tunnel_req_id"],
                            "reply": {
                                "request_id": frame["body"]["request_id"],
                                "g2a_version": g2a_origin::G2A_WIRE_VERSION,
                                "acceptance": "accepted", "result": result,
                            }
                        }),
                    )
                    .unwrap();
            };
            while !goal.is_finished() {
                assert!(Instant::now() < deadline, "goal did not settle");
                let Ok(raw) = down.recv_timeout(Duration::from_millis(50)) else {
                    continue;
                };
                let frame: Value = serde_json::from_str(&raw).unwrap();
                let result = match frame["body"]["operation"].as_str().unwrap() {
                    "context.pull" => {
                        pulls += 1;
                        refreshed.clone()
                    }
                    "queue.submit" => {
                        queues += 1;
                        assert_eq!(frame["body"]["payload"]["steps"][0]["method_id"], "#01");
                        assert_eq!(frame["body"]["payload"]["steps"][0]["actor"], "player");
                        let receipt = json!({
                            "queue_state": "completed", "latest_context": refreshed,
                            "step_receipts": [{"step_index": 0, "method_id": "#01", "actor": "player",
                                "state": "succeeded", "effect_summary": {"changed": true}}],
                        });
                        if with_step && chats.is_empty() {
                            // Prove chat does not wait behind the queue settlement RPC.
                            held_submission = Some((frame, receipt));
                            continue;
                        }
                        receipt
                    }
                    "context.query" => {
                        queries += 1;
                        if push_refresh {
                            session.lock().unwrap().set_context(&refreshed);
                        }
                        json!({"slot_id": "s1", "epoch": 2, "slices": {
                            "reference": {"entries": [{"id": "entry"}, {"id": "shared"}]}
                        }})
                    }
                    "chat.send" => {
                        assert_eq!(
                            second_round_started.load(Ordering::Acquire),
                            !with_step,
                            "chat arrived in the wrong planning round"
                        );
                        chats.push(
                            frame["body"]["payload"]["text"]
                                .as_str()
                                .unwrap()
                                .to_string(),
                        );
                        json!({})
                    }
                    other => panic!("unexpected operation: {other}"),
                };
                respond(&frame, result);
                if !chats.is_empty() {
                    if let Some((frame, receipt)) = held_submission.take() {
                        respond(&frame, receipt);
                    }
                }
            }
            planner.join().unwrap();
            let result = goal.join().unwrap().unwrap();
            let expected = if with_step {
                "Confirmed action."
            } else {
                reply.unwrap_or("I will check.")
            };
            assert_eq!(queries, usize::from(lookup));
            assert_eq!(queues, usize::from(with_step || !lookup));
            assert_eq!(pulls, usize::from(with_step));
            if with_step || push_refresh {
                assert!(session
                    .lock()
                    .unwrap()
                    .context()
                    .unwrap()
                    .get("matched_cold_slices")
                    .is_none());
            }
            assert_eq!(result["rounds_executed"], 2);
            assert_eq!(result["goal_status"], status);
            assert_eq!(chats, [expected]);
            assert_eq!(result["reply_text"], expected);
            assert_eq!(result["chat_delivered"], true);
        }
    }

    #[test]
    fn protocol_receipt_state_is_independent_of_application_effect_values() {
        assert!(!step_receipt_failed(&json!({
            "state": "succeeded", "effect_summary": {"changed": false, "error": "diagnostic"}
        })));
        assert!(step_receipt_failed(
            &json!({"state": "failed", "effect_summary": {}})
        ));
        assert!(step_receipt_failed(&json!({"state": "cancelled"})));
    }

    #[test]
    fn query_reply_must_match_slot_and_epoch_and_contain_results() {
        let mut dest = serde_json::Map::new();
        let mut reply = json!({
            "slot_id": "slot-a", "epoch": 3,
            "slices": {"a": {"slice_key": "a", "entries": [{"id": "entry"}]}}
        });
        assert!(!merge_context_query_reply(&mut dest, &reply, "slot-b", 3));
        assert!(!merge_context_query_reply(&mut dest, &reply, "slot-a", 4));
        assert!(dest.is_empty());
        assert!(merge_context_query_reply(&mut dest, &reply, "slot-a", 3));
        reply["slices"] = json!({});
        assert!(!merge_context_query_reply(&mut dest, &reply, "slot-a", 3));
        assert_eq!(dest.len(), 1);
    }

    #[test]
    fn epistemic_delta_captures_transient_reveals_and_preserves_them_after_reconcealment() {
        let mut obs = VecDeque::new();
        let c1 = json!({
            "rev": 1,
            "state_brief": {
                "module": {
                    "items": [
                        {"id": 0, "state": "hidden"},
                        {"id": 1, "state": "hidden"}
                    ]
                }
            }
        });
        let c2 = json!({
            "rev": 2,
            "state_brief": {
                "module": {
                    "items": [
                        {"id": 0, "state": "open", "secret": "alpha"},
                        {"id": 1, "state": "hidden"}
                    ]
                }
            }
        });
        let c3 = json!({
            "rev": 3,
            "state_brief": {
                "module": {
                    "items": [
                        {"id": 0, "state": "hidden"},
                        {"id": 1, "state": "hidden"}
                    ]
                }
            }
        });
        record_passive_epistemic_delta(&mut obs, &c1, &c2, None);
        assert_eq!(obs.len(), 1);
        assert!(obs[0].to_string().contains("alpha"));
        // Re-concealing back to hidden must NOT overwrite or add noise
        record_passive_epistemic_delta(&mut obs, &c2, &c3, None);
        assert_eq!(obs.len(), 1);
    }

    #[test]
    fn merge_queried_cold_slices_accumulates_without_duplicates() {
        let mut dest = serde_json::Map::new();
        merge_queried_cold_slices(
            &mut dest,
            &json!({
                "catalog_a": {
                    "slice_key": "catalog_a",
                    "entries": [{"id": "e1"}, {"id": "e2"}]
                }
            }),
        );
        merge_queried_cold_slices(
            &mut dest,
            &json!({
                "catalog_a": {
                    "slice_key": "catalog_a",
                    "entries": [{"id": "e2"}, {"id": "e3"}]
                },
                "catalog_b": {
                    "slice_key": "catalog_b",
                    "entries": [{"id": "b1"}]
                }
            }),
        );
        assert_eq!(dest["catalog_a"]["entries"].as_array().unwrap().len(), 3);
        assert_eq!(dest["catalog_b"]["entries"].as_array().unwrap().len(), 1);
    }

    pub(super) fn make_session(psid: &str, in_flight: usize, last_active: u64) -> ProviderSession {
        let now = now_ms();
        ProviderSession {
            provider_session_id: psid.to_string(),
            g2a_session_id: format!("g2a-{psid}"),
            tenant_id: "t1".to_string(),
            player_id: "p1".to_string(),
            game_instance_id: "g1".to_string(),
            slot_id: "s1".to_string(),
            namespace: "ns1".to_string(),
            scope_digest: "sd".to_string(),
            frozen_scope: json!({}),
            capabilities: Vec::new(),
            endpoint: CoreEndpoint::Direct {
                core_url: "http://127.0.0.1:9".to_string(),
                core_token: "tok".to_string(),
            },
            planner_mode: "llm".to_string(),
            ai_override: None,
            auto_submit: true,
            auto_react_events: true,
            reaction: reaction::ReactionState::default(),
            state: "active".to_string(),
            latest_context: Some(ResidentContext::new(json!({
                "epoch": 2,
                "rev": 7,
                "state_brief": {"data": "x".repeat(512)}
            }))),
            context_evicted: false,
            last_known_epoch: 2,
            last_known_rev: 7,
            active_goals_in_flight: in_flight,
            last_active_ms: last_active,
            last_reacted_key: None,
            goal_generation: 0,
            active_goal_objective: None,
            active_goal_round: 0,
            active_goal_queue_id: None,
            confirmation_queue_id: None,
            pending_confirmation_queue: None,
            memory_epoch: 2,
            epoch_observations: VecDeque::new(),
            epoch_refreshes: VecDeque::new(),
            epoch_observation_count: 0,
            dialogue_turns: VecDeque::new(),
            dialogue_reset: 0,
            recent_outcomes: VecDeque::new(),
            activities: VecDeque::new(),
            next_activity_seq: 1,
            cumulative_usage: UsageMetrics::default(),
            created_ms: now,
            updated_ms: now,
        }
    }

    #[test]
    fn dialogue_recall_is_same_epoch_bounded_and_clear_fenced() {
        let mut s = make_session("fixture", 0, now_ms());
        s.commit_dialogue(1, 2, 0, "old generation", "completed", "answer");
        s.commit_dialogue(0, 0, 0, "unknown epoch", "completed", "answer");
        s.commit_dialogue(0, 2, 0, "ack only", "completed", "⚡ ack");
        assert!(s.recall_dialogue(2).is_none());
        for n in 0..7 {
            s.commit_dialogue(0, 2, 0, &format!("request {n}"), "completed", "answer");
        }
        assert_eq!(s.dialogue_turns.len(), 6);
        assert!(s.recall_dialogue(3).is_none());
        let recall = s.recall_dialogue(2).unwrap();
        let decoded: Value = serde_json::from_str(&recall).unwrap();
        assert_eq!(decoded["prior_dialogue"].as_array().unwrap().len(), 3);
        assert_eq!(decoded["prior_dialogue"][0]["objective"], "request 4");
        assert_eq!(decoded["prior_dialogue"][2]["delivered_reply"], "answer");
        s.commit_dialogue(0, 2, 0, &"测".repeat(900), "completed", &"\0".repeat(900));
        assert!(s.recall_dialogue(2).unwrap().len() <= 1024);
        s.clear_epoch_memory();
        s.commit_dialogue(0, 2, 0, "before clear", "completed", "answer");
        assert!(s.recall_dialogue(2).is_none());
        s.state = "closed".into();
        s.commit_dialogue(0, 2, s.dialogue_reset, "after close", "completed", "answer");
        assert!(s.recall_dialogue(2).is_none());
    }

    #[test]
    fn push_and_settlement_persist_one_attributed_observation_each() {
        let service = ProviderService::new(ProviderConfig {
            provider_id: "fixture".into(),
            provider_name: "Fixture".into(),
            listen_addr: "127.0.0.1:0".into(),
            api_key: String::new(),
            relay_token: String::new(),
            planner_mode: "llm".into(),
            db_path: ":memory:".into(),
            ai: None,
            pricing: Default::default(),
            heartbeat_interval_sec: 5,
            idle_evict_ms: 0,
        })
        .unwrap();
        let mut s = make_session("fixture", 0, now_ms());
        s.endpoint = CoreEndpoint::Relay {
            hub_id: "hub".into(),
            core_token: String::new(),
            relay: Arc::clone(&service.relay),
        };
        let sid = s.g2a_session_id.clone();
        let ns = s.namespace.clone();
        let session = Arc::new(Mutex::new(s));
        service
            .sessions
            .write()
            .unwrap()
            .insert("fixture".into(), Arc::clone(&session));
        service
            .g2a_index
            .write()
            .unwrap()
            .insert(sid.clone(), "fixture".into());
        let push = json!({"epoch":2,"rev":8,"allowed_timeline_tags":["alpha"],"state_brief":{"data":null,"first":{"known":true}}});
        service.handle_hub_event(
            "hub",
            json!({"session_id":sid,"event":"context.push","payload":push}),
        );
        let settled = json!({"epoch":2,"rev":9,"allowed_timeline_tags":["alpha"],"state_brief":{"data":null,"first":{"known":true},"second":{"known":true}}});
        service.update_session_progress(&session, 0, &settled, None, &[]);
        service.handle_hub_event(
            "hub",
            json!({"session_id":sid,"event":"context.push","payload":settled}),
        );
        let recall =
            service.compose_epoch_memories(&session, &ns, 2, &settled, &[], &HashSet::new(), None);
        assert_eq!(recall.len(), 2);
        for (record, rev) in recall.iter().zip([8, 9]) {
            let decoded: Value = serde_json::from_str(record).unwrap();
            assert_eq!(decoded["timeline"], "alpha");
            assert_eq!(decoded["rev"], rev);
        }
        assert_eq!(
            service
                .store
                .recall_for_epoch_and_timelines(&ns, 3, &["alpha".into()], 10),
            recall
        );
        assert!(service.store.recall_for_epoch(&ns, 3, 10).is_empty());
        let slot = session.lock().unwrap().slot_id.clone();
        service.clear_slot_memories(&slot).unwrap();
        assert!(session.lock().unwrap().epoch_observations.is_empty());
        assert!(service.store.recall_for_epoch(&ns, 2, 10).is_empty());
    }

    #[test]
    fn late_chat_is_fenced_by_generation_epoch_and_stop_events() {
        let service = ProviderService::new(ProviderConfig {
            provider_id: "fixture".into(),
            provider_name: "Fixture".into(),
            listen_addr: "127.0.0.1:0".into(),
            api_key: String::new(),
            relay_token: String::new(),
            planner_mode: "llm".into(),
            db_path: ":memory:".into(),
            ai: None,
            pricing: Default::default(),
            heartbeat_interval_sec: 5,
            idle_evict_ms: 0,
        })
        .unwrap();
        let down = service.relay.subscribe_downlink("hub");
        let endpoint = CoreEndpoint::Relay {
            hub_id: "hub".into(),
            core_token: String::new(),
            relay: Arc::clone(&service.relay),
        };
        let mut fixture = make_session("fixture", 1, now_ms());
        fixture.endpoint = endpoint.clone();
        fixture.active_goal_objective = Some("fixture objective".into());
        fixture.active_goal_round = 1;
        fixture.active_goal_queue_id = Some("Q-current".into());
        let sid = fixture.g2a_session_id.clone();
        let session = Arc::new(Mutex::new(fixture));
        service
            .sessions
            .write()
            .unwrap()
            .insert("fixture".into(), Arc::clone(&session));
        service
            .g2a_index
            .write()
            .unwrap()
            .insert(sid.clone(), "fixture".into());
        let send = |gen, epoch| {
            service
                .spawn_deliver_chat(
                    &GoalFence::new(&session, gen, epoch),
                    &endpoint,
                    &sid,
                    "player_only",
                    "reply",
                )
                .unwrap()
        };
        assert!(!send(1, 2).join().unwrap());
        assert!(!send(0, 1).join().unwrap());
        assert!(down.try_recv().is_err());
        let live = send(0, 2);
        let frame: Value =
            serde_json::from_str(&down.recv_timeout(Duration::from_secs(2)).unwrap()).unwrap();
        assert_eq!(frame["body"]["operation"], "chat.send");
        service
            .relay
            .handle_uplink(
                "hub",
                json!({
                    "kind": "reply", "tunnel_req_id": frame["tunnel_req_id"],
                    "reply": {
                        "request_id": frame["body"]["request_id"],
                        "g2a_version": g2a_origin::G2A_WIRE_VERSION, "acceptance": "accepted",
                        "result": {}
                    }
                }),
            )
            .unwrap();
        assert!(live.join().unwrap());

        service.handle_hub_event(
            "hub",
            json!({
                "session_id": sid, "event": "queue.cancelled",
                "payload": {"epoch": 2, "queue_id": "Q-old"},
            }),
        );
        service.handle_hub_event(
            "wrong-hub",
            json!({"session_id": sid, "event": "execution.stopped"}),
        );
        assert!(GoalFence::new(&session, 0, 2).is_live());
        service.handle_hub_event(
            "hub",
            json!({
                "session_id": sid, "event": "execution.stopped", "payload": {"epoch": 2}
            }),
        );
        assert!(!send(0, 2).join().unwrap());
        {
            let mut s = session.lock().unwrap();
            assert_eq!(s.goal_generation, 1);
            assert!(s.active_goal_objective.is_none());
            assert_eq!(s.active_goal_round, 0);
            s.active_goal_objective = Some("next objective".into());
            s.active_goal_round = 1;
            s.active_goal_queue_id = Some("Q-next".into());
        }
        service
            .relay
            .handle_uplink(
                "hub",
                json!({
                    "kind": "event", "event": {"session_id": sid, "event": "queue.cancelled",
                        "payload": {"epoch": 2, "queue_id": "Q-next"}}
                }),
            )
            .unwrap();
        assert!(!send(1, 2).join().unwrap());
        assert!(down.try_recv().is_err());
        let s = session.lock().unwrap();
        assert_eq!(s.goal_generation, 2);
        assert!(s.active_goal_objective.is_none());
        assert!(s.active_goal_queue_id.is_none());
    }

    #[test]
    #[ignore = "manual paired release benchmark"]
    fn perf_module_one_stats() {
        let svc = ProviderService::new(ProviderConfig {
            provider_id: "perf-fixture".into(),
            provider_name: "Perf fixture".into(),
            listen_addr: "127.0.0.1:0".into(),
            api_key: String::new(),
            relay_token: String::new(),
            planner_mode: "llm".into(),
            db_path: ":memory:".into(),
            ai: None,
            pricing: crate::provider::PricingConfig::default(),
            heartbeat_interval_sec: 5,
            idle_evict_ms: 5_000,
        })
        .unwrap();
        let mut map = svc.sessions.write().unwrap();
        for i in 0..500 {
            let id = format!("fixture-{i}");
            let mut session = make_session(&id, 1, now_ms());
            session.set_context(&json!({
                "epoch": 2, "rev": 7,
                "state_brief": (0..48).map(|n| json!({
                    "id": n, "label": "可见摘要 \\ <sample> \"".repeat(4), "value": n as f64 / 13.0
                })).collect::<Vec<_>>()
            }));
            map.insert(id, Arc::new(Mutex::new(session)));
        }
        drop(map);
        assert_eq!(svc.memory_stats_json()["resident_context_sessions"], 500);
        crate::provider::perf::measure("memory-stats-500", 100, || {
            std::hint::black_box(svc.memory_stats_json());
        });
    }

    #[test]
    fn query_round_can_finish_while_a_queue_call_is_unsettled() {
        let relay = Arc::new(RelayBridge::new());
        let down = relay.subscribe_downlink("hub");
        let endpoint = CoreEndpoint::Relay {
            hub_id: "hub".into(),
            core_token: String::new(),
            relay: Arc::clone(&relay),
        };
        let mut session = make_session("fixture", 1, now_ms());
        session.active_goal_objective = Some("fixture".into());
        let round = QueryRound {
            endpoint: endpoint.clone(),
            session_id: session.g2a_session_id.clone(),
            slot_id: session.slot_id.clone(),
            epoch: 2,
            generation: 0,
            session: Arc::new(Mutex::new(session)),
            budget: Arc::new(Mutex::new(QueryBudget::default())),
            total_attempts: Arc::new(AtomicU64::new(0)),
            result: Arc::new(Mutex::new(None)),
        };
        let spec = crate::provider::ContextQuerySpec {
            slice_keys: vec!["a".into()],
            ..Default::default()
        };
        let receive = || {
            let raw = down.recv_timeout(Duration::from_secs(2)).unwrap();
            serde_json::from_str::<Value>(&raw).unwrap()
        };
        let reply = |frame: Value, result: Value| {
            relay
                .handle_uplink(
                    "hub",
                    json!({
                        "kind": "reply",
                        "tunnel_req_id": frame["tunnel_req_id"],
                        "reply": {
                            "request_id": frame["body"]["request_id"],
                            "g2a_version": g2a_origin::G2A_WIRE_VERSION,
                            "acceptance": "accepted",
                            "result": result
                        }
                    }),
                )
                .unwrap();
        };
        std::thread::scope(|scope| {
            let queue = scope
                .spawn(|| endpoint.call_core("queue.submit", Some(&round.session_id), json!({})));
            let queue_frame = receive();
            assert_eq!(queue_frame["body"]["operation"], "queue.submit");
            let lookup = scope.spawn(|| round.prefetch(&[spec.clone(), spec.clone()]));
            let query_frame = receive();
            assert_eq!(query_frame["body"]["operation"], "context.query");
            reply(
                query_frame,
                json!({
                    "slot_id": "s1", "epoch": 2,
                    "slices": {"a": {"entries": [{"id": "entry"}]}}
                }),
            );
            lookup.join().unwrap();
            assert!(!queue.is_finished());
            reply(queue_frame, json!({"queue_state": "completed"}));
            queue.join().unwrap().unwrap();
        });
        assert!(round
            .take_or_run(std::slice::from_ref(&spec))
            .slices
            .contains_key("a"));
        assert!(!round.take_or_run(&[spec]).started);
        assert_eq!(round.total_attempts.load(Ordering::Relaxed), 1);
        round.session.lock().unwrap().goal_generation += 1;
        assert!(
            !round
                .take_or_run(&[crate::provider::ContextQuerySpec::default()])
                .started
        );
    }

    #[test]
    fn idle_session_eviction_drops_resident_context_bytes_to_zero_while_protecting_in_flight() {
        let cfg = ProviderConfig {
            provider_id: "test-prov".to_string(),
            provider_name: "Test".to_string(),
            listen_addr: "127.0.0.1:0".to_string(),
            api_key: String::new(),
            relay_token: String::new(),
            planner_mode: "llm".to_string(),
            ai: None,
            db_path: ":memory:".to_string(),
            pricing: crate::provider::PricingConfig::default(),
            heartbeat_interval_sec: 5,
            idle_evict_ms: 5_000,
        };
        let svc = ProviderService::new(cfg).expect("in-memory provider service");
        let now = now_ms();

        {
            let mut map = svc.sessions.write().unwrap();
            map.insert(
                "ps-idle".to_string(),
                Arc::new(Mutex::new(make_session(
                    "ps-idle",
                    0,
                    now.saturating_sub(10_000),
                ))),
            );
            map.insert(
                "ps-busy".to_string(),
                Arc::new(Mutex::new(make_session(
                    "ps-busy",
                    1,
                    now.saturating_sub(10_000),
                ))),
            );
        }

        let replacement = json!({
            "epoch": 2, "rev": 8, "payload": ["摘要😀", "\u{0}\\\"\n", -0.5, 1e-12, null]
        });
        svc.lookup_session("ps-idle")
            .unwrap()
            .lock()
            .unwrap()
            .set_context(&replacement);
        let idle_bytes = replacement.to_string().len();
        let busy_bytes = make_session("fixture", 1, now)
            .context()
            .unwrap()
            .to_string()
            .len();
        let before = svc.memory_stats_json();
        assert_eq!(before["resident_context_sessions"], 2);
        assert_eq!(before["resident_context_bytes"], idle_bytes + busy_bytes);

        let sweep = svc.evict_idle_sessions(5_000);
        assert_eq!(sweep["evicted_now"], 1);
        assert_eq!(sweep["freed_bytes_now"], idle_bytes);
        assert_eq!(sweep["memory_stats"]["resident_context_bytes"], busy_bytes);
        assert_eq!(sweep["memory_stats"]["resident_context_sessions"], 1);
        assert_eq!(sweep["memory_stats"]["evicted_idle_sessions"], 1);

        // Once busy session finishes goal, full sweep drops resident_context_bytes to 0!
        {
            let map = svc.sessions.read().unwrap();
            let mut busy = map.get("ps-busy").unwrap().lock().unwrap();
            busy.active_goals_in_flight = 0;
        }
        let sweep2 = svc.evict_idle_sessions(0);
        assert_eq!(sweep2["evicted_now"], 1);
        assert_eq!(sweep2["freed_bytes_now"], busy_bytes);
        assert_eq!(
            sweep2["memory_stats"]["total_evicted_bytes"],
            idle_bytes + busy_bytes
        );
        assert_eq!(sweep2["memory_stats"]["resident_context_sessions"], 0);
        assert_eq!(sweep2["memory_stats"]["resident_context_bytes"], 0);
        assert_eq!(sweep2["memory_stats"]["evicted_idle_sessions"], 2);

        // Verify summary_json preserves latest_epoch/latest_rev even with 0 resident context bytes!
        let summary = svc.get_session("ps-idle").unwrap();
        assert_eq!(summary["context_resident"], false);
        assert_eq!(summary["context_evicted"], true);
        assert_eq!(summary["latest_epoch"], 2);
        assert_eq!(summary["latest_rev"], 8);
        let idle = svc.lookup_session("ps-idle").unwrap();
        idle.lock().unwrap().goal_generation = 2;
        svc.update_session_progress(
            &idle,
            1,
            &json!({"epoch": 2, "rev": 9}),
            Some(json!({"queue_id": "obsolete"})),
            &[json!({"obsolete": true})],
        );
        let s = idle.lock().unwrap();
        assert!(s.latest_context.is_none());
        assert!(s.pending_confirmation_queue.is_none());
        assert!(s.recent_outcomes.is_empty());
    }
}

fn parse_ai_override(v: &Value) -> Option<AiEndpointConfig> {
    if !v.is_object() {
        return None;
    }
    let base_url = v["base_url"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let model = v["model"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("gpt-6.2-sol")
        .to_string();
    let api_key = v["api_key"].as_str().unwrap_or("").to_string();
    let timeout_ms = v["timeout_ms"].as_u64().unwrap_or(90_000);
    let request_profile = v["request_profile"]
        .as_str()
        .unwrap_or("standard")
        .to_string();
    let api_style = v["api_style"].as_str().unwrap_or("auto").to_string();
    Some(AiEndpointConfig {
        base_url,
        api_key,
        model,
        timeout_ms,
        request_profile,
        api_style,
    })
}

fn verify_authorize_digests(r: &Value) -> Result<(), String> {
    let f = &r["frozen_scope"];
    let sdk_f = jcs::parse_strict_json(&f.to_string()).map_err(|_| "invalid_frozen_scope_json")?;
    let grant_digest =
        jcs::digest_sha256("g2a.scope.v1", &sdk_f).map_err(|_| "scope_digest_compute_error")?;
    if r["scope_digest"].as_str() != Some(grant_digest.as_str()) {
        return Err("scope_digest_mismatch".to_string());
    }
    if let Some(caps_arr) = r["capability_table"].as_array() {
        let mut caps = caps_arr.clone();
        caps.sort_by(|a, b| a["method_id"].as_str().cmp(&b["method_id"].as_str()));
        let sdk_caps = jcs::parse_strict_json(&Value::Array(caps).to_string())
            .map_err(|_| "invalid_capabilities_json")?;
        let cap_digest =
            jcs::digest_sha256("g2a.cap.v1", &sdk_caps).map_err(|_| "cap_digest_error")?;
        if r["capability_table_digest"].as_str() != Some(cap_digest.as_str())
            || f["capability_table_digest"].as_str() != Some(cap_digest.as_str())
        {
            return Err("capability_table_digest_mismatch".to_string());
        }
    }
    Ok(())
}

type PrelaunchedStreamSlot = Arc<Mutex<Option<Receiver<StreamPlanEvent>>>>;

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

fn opening_handoff(plan: &PlanOutput) -> (ThinkingTempo, Option<String>) {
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

#[allow(clippy::too_many_arguments)]
fn spawn_live_plan_stream(
    store: Arc<ProviderStore>,
    endpoint_negotiation: Arc<EndpointNegotiation>,
    tenant_id: String,
    shared_usage: Arc<Mutex<UsageMetrics>>,
    planner_mode: String,
    live_ai: Option<AiEndpointConfig>,
    override_ai: Option<AiEndpointConfig>,
    capabilities: Vec<Value>,
    frozen_scope: Value,
    context: Value,
    goal_view: ActiveGoalPromptView,
    command_override: Option<String>,
    recalled: Vec<String>,
    recent_tail: Vec<Value>,
    auto_prelaunch_gear2: bool,
    query_round: Option<QueryRound>,
) -> (Receiver<StreamPlanEvent>, PrelaunchedStreamSlot) {
    let (tx, rx) = channel();
    let gear2_slot: PrelaunchedStreamSlot = Arc::new(Mutex::new(None));
    let gear2_slot_worker = Arc::clone(&gear2_slot);

    std::thread::spawn(move || {
        let tx_reply = tx.clone();
        let tx_step = tx.clone();
        let res = plan_turn_live(
            &endpoint_negotiation,
            &planner_mode,
            live_ai.as_ref(),
            override_ai.as_ref(),
            &capabilities,
            &frozen_scope,
            &context,
            Some(&goal_view),
            command_override.as_deref(),
            &recalled,
            &recent_tail,
            move |early_txt| {
                let _ = tx_reply.send(StreamPlanEvent::EarlyReply(early_txt.to_string()));
            },
            move |event| {
                let _ = tx_step.send(event);
            },
        );
        if let Ok(ref p) = res {
            store.record_usage(&tenant_id, &p.usage);
            if let Ok(mut u) = shared_usage.lock() {
                u.prompt_tokens += p.usage.prompt_tokens;
                u.completion_tokens += p.usage.completion_tokens;
                u.total_tokens += p.usage.total_tokens;
                u.billable_calls += p.usage.billable_calls;
                u.model = p.usage.model.clone();
                u.planner = p.usage.planner.clone();
            }

            if let Some(query) = query_round.filter(|_| !p.context_queries.is_empty()) {
                query.prefetch(&p.context_queries);
            }

            // Dual-Gear Instant Overlap:
            // The millisecond Gear 1 (`OpeningImpulse`) finishes streaming with `goal_status == "continue"`,
            // immediately launch Gear 2 (`FastIntuition`, 32 steps) WITHOUT waiting for `queue.submit` animation
            // (skipping speculative pre-launch only when a step mutates a discrete `target_id` grant list).
            let mutates_discrete_target =
                p.steps.iter().any(|st| st.args.get("target_id").is_some());
            if auto_prelaunch_gear2
                && p.goal_status == "continue"
                && p.context_queries.is_empty()
                && (p.steps.is_empty() || (p.steps.len() >= 6 && !mutates_discrete_target))
            {
                let (tempo, feedback) = opening_handoff(p);
                let in_flight_qsteps: Vec<Value> = p
                    .steps
                    .iter()
                    .enumerate()
                    .map(|(i, st)| st.to_queue_step(i))
                    .collect();
                let g2_view = ActiveGoalPromptView {
                    goal_id: goal_view.goal_id.clone(),
                    objective: goal_view.objective.clone(),
                    round: goal_view.round + 1,
                    max_rounds: goal_view.max_rounds,
                    max_plan_steps: goal_view.max_plan_steps,
                    remaining_actions: goal_view
                        .remaining_actions
                        .saturating_sub(in_flight_qsteps.len()),
                    tempo,
                    consecutive_stalls: 0,
                    plan_summary: p.plan_summary.clone(),
                    runtime_feedback: if in_flight_qsteps.is_empty() {
                        feedback
                    } else {
                        Some("初始批次尚未确认，请仅提出前置条件已经成立的后续步骤。".to_string())
                    },
                    in_flight_steps: in_flight_qsteps,
                    queried_cold_slices: goal_view.queried_cold_slices.clone(),
                };
                let (g2_rx, _) = spawn_live_plan_stream(
                    store,
                    endpoint_negotiation,
                    tenant_id,
                    shared_usage,
                    planner_mode,
                    live_ai,
                    override_ai,
                    capabilities,
                    frozen_scope,
                    context,
                    g2_view,
                    command_override,
                    recalled,
                    recent_tail,
                    false,
                    None,
                );
                if let Ok(mut slot_guard) = gear2_slot_worker.lock() {
                    *slot_guard = Some(g2_rx);
                }
            }
        }
        let _ = tx.send(StreamPlanEvent::Done(res));
    });
    (rx, gear2_slot)
}
