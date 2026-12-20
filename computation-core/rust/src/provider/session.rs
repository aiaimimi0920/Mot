use crate::id;
use crate::provider::llm::{
    plan_turn, sanitize_and_validate_steps, validate_followup_steps, verify_ai_connectivity,
    warm_up_ai_endpoint_async, ActiveGoalPromptView, AiEndpointConfig, EndpointNegotiation,
    StreamPlanEvent, ThinkingTempo,
};
use crate::provider::memory_remote::MemoryRemote;
use crate::provider::store::{ProviderStore, MEMORY_HISTORY_LIMIT};
use crate::provider::transport::{CoreEndpoint, RelayBridge};
use crate::provider::{
    now_ms, ActivityRecord, MemorySearchConfig, PlanOutput, ProviderConfig, UsageMetrics,
};
use g2a_origin::jcs;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

mod ai_settings;
pub use ai_settings::AiSettings;
mod command_receipts;
mod goal_activity;
mod goal_fence;
mod goal_flow;
mod goal_history;
mod goal_recovery;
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
mod plan_stream;
use plan_stream::{opening_handoff, GoalPlanner, PlanStream, RoundInput};
#[cfg(test)]
mod planning_lifecycle_tests;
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
mod read_only_intent;
use goal_fence::{interrupt_goal, ActiveGoalFlightGuard, ConfirmationFlightGuard, GoalFence};
use goal_flow::{round_needs_post_verify, ChatDeliveries, EvidenceSignature, GoalProgress};
use goal_history::{GoalHistory, Settlement};
use goal_recovery::{Branch, Recovery};
use query::{QueryBudget, QueryRound};

const MAX_GOAL_ROUNDS: usize = 32;
const MAX_GOAL_TOTAL_ACTIONS: usize = 160;
const MAX_PLAN_STEPS_PER_ROUND: usize = 32;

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
    action_window_negotiated: bool,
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
    commands: command_receipts::CommandReceipts,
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
        self.commands.forget_contents();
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
            "proactive_enabled": self.reaction.enabled && self.auto_react_events && self.auto_submit,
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

pub struct ProviderService {
    pub config: ProviderConfig,
    pub store: Arc<ProviderStore>,
    pub relay: Arc<RelayBridge>,
    memory_remote: MemoryRemote,
    endpoint_negotiation: Arc<EndpointNegotiation>,
    ai_settings: AiSettings,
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
        Self::new_with_settings(config, memory, AiSettings::Persistent)
    }

    pub fn new_with_settings(
        config: ProviderConfig,
        memory: MemorySearchConfig,
        ai_settings: AiSettings,
    ) -> Result<Arc<Self>, String> {
        Self::start(config, memory, ai_settings, None)
    }

    pub fn start(
        mut config: ProviderConfig,
        memory: MemorySearchConfig,
        ai_settings: AiSettings,
        desktop_owner: Option<String>,
    ) -> Result<Arc<Self>, String> {
        let mut store = ProviderStore::open(&config.db_path)?;
        if let Some(owner) = desktop_owner {
            if ai_settings != AiSettings::Session {
                return Err("desktop_requires_session_ai".into());
            }
            store.enable_billing(&config, owner)?;
        }
        let store = Arc::new(store);
        let (initial_ai, endpoint_negotiation) = ai_settings.initialize(&mut config, &store)?;
        let relay = Arc::new(RelayBridge::new());
        let initial_planner = config.planner_mode.clone();
        let svc = Arc::new(Self {
            config,
            store,
            relay: relay.clone(),
            memory_remote: MemoryRemote::new(memory),
            endpoint_negotiation,
            ai_settings,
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
        let next_key = self.resolve_ai_key(&req)?;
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
            self.replace_ai(None)?;
            return Ok(self.info_json());
        }

        if let Some(raw_url) = req["base_url"].as_str().map(str::trim) {
            if raw_url.is_empty() {
                self.replace_ai(None)?;
            } else {
                let prev = self.current_ai_config();
                let model = req["model"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| prev.as_ref().map(|p| p.model.clone()))
                    .unwrap_or_else(|| "gpt-6.2-sol".to_string());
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
                    api_key: next_key,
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

                self.replace_ai(Some(next_cfg))?;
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
        if self
            .store
            .billing
            .as_ref()
            .is_some_and(|scope| scope.owner != tenant_id)
        {
            return Err("desktop_tenant_mismatch".into());
        }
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

        // A paid account can authorize game-originated player commands without
        // also opting into model spend on unprompted observations.
        let allow_proactive = match req.get("allow_proactive") {
            None => true, // legacy and standalone callers
            Some(value) => value.as_bool().ok_or("invalid_allow_proactive")?,
        };
        let mut extensions = vec![
            json!({"name":"org.g2a.narrative.timeline.v1", "required":false}),
            json!({"name":ACTION_WINDOW_EXTENSION, "required":false}),
        ];
        if allow_proactive {
            extensions.push(json!({"name":reaction::EXTENSION, "required":false}));
        }
        let mut auth_payload = json!({
            "slot_id": slot_id,
            "requested_scope": requested_scope,
            "extensions": extensions,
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
            action_window_negotiated: auth_res["negotiated_extensions"]
                .as_array()
                .is_some_and(|exts| exts.iter().any(|ext| ext == ACTION_WINDOW_EXTENSION)),
            reaction: reaction::ReactionState::new(
                allow_proactive
                    && auth_res["negotiated_extensions"]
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
            commands: Default::default(),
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
            action_window_negotiated,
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
                s.action_window_negotiated,
                s.recent_outcomes.iter().cloned().collect::<Vec<Value>>(),
                gen_id,
            )
        };
        let _flight_guard = ActiveGoalFlightGuard {
            arc_s: Arc::clone(&arc_s),
            generation: my_gen,
        };

        let supplied_context = req["context"].is_object();
        let mut cur_context = if supplied_context {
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

        // A remotely supplied placeholder context cannot mint or refresh an
        // action window. Capture the trusted value once, before planning.
        let action_window = if action_window_negotiated {
            if supplied_context && reserved_generation.is_none() {
                endpoint
                    .call_core("context.pull", Some(&g2a_sid), json!({}))
                    .ok()
                    .and_then(|ctx| ctx["mot_action_window"].as_str().map(str::to_owned))
            } else {
                cur_context["mot_action_window"].as_str().map(str::to_owned)
            }
        } else {
            None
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
        // The reserved generation carries a fresh authenticated Hub command, not
        // a caller-supplied projection. A manual invoke can supply its own current
        // command explicitly. Neither an old board snapshot nor model speech may
        // set (or relax) this turn's restriction.
        let current_instruction = match (reserved_generation, trigger.as_str()) {
            (Some(_), "player_command") => req["context"]["player_command"].as_str(),
            (None, "player_command") => command_override.as_deref(),
            _ => None,
        };
        let snapshot_unavailable = reserved_generation.is_some()
            && trigger == "player_command"
            && reaction::uninitialized_baseline(&cur_context);
        let withdrawal_turn = action_window_negotiated
            && reserved_generation.is_some()
            && trigger == "player_command"
            && cur_context["mot_action_withdrawal"] == true;
        // This one-turn safeguard is specific to explicit hints about a known
        // current Sokoban board from a real Hub-originated player event.
        let current_board_hint = reserved_generation.is_some()
            && current_instruction.is_some_and(current_sokoban_hint)
            && sokoban_board_rows(&cur_context).is_some();
        let read_only = snapshot_unavailable
            || current_board_hint
            || withdrawal_turn
            || current_instruction.is_some_and(read_only_intent::requested);
        // Reduce only the per-turn view. The Hub's actual frozen authorization
        // remains authoritative and is not changed for this or future turns.
        let frozen_scope = if read_only {
            let mut scope = frozen_scope;
            scope["permitted_methods"] = json!({});
            scope
        } else if automatic_reaction {
            reaction::companion_scope(&frozen_scope)
        } else {
            frozen_scope
        };
        let planner_command = (trigger == "player_command").then(|| objective.clone());

        let auto_submit = req["auto_submit"].as_bool().unwrap_or(default_auto_submit);
        let one_direction = (auto_submit && !read_only)
            .then(|| current_instruction.and_then(single_direction_step))
            .flatten();
        let max_rounds = if snapshot_unavailable || current_board_hint || one_direction.is_some() {
            1
        } else if automatic_reaction {
            2
        } else {
            req["max_rounds"]
                .as_u64()
                .map(|n| (n as usize).clamp(1, 48))
                .unwrap_or(if auto_submit { MAX_GOAL_ROUNDS } else { 1 })
        };
        let mut max_plan_steps = if read_only {
            0
        } else if one_direction.is_some() {
            1
        } else if automatic_reaction {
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

        let mut remaining_actions = if read_only {
            0
        } else if one_direction.is_some() {
            1
        } else if automatic_reaction {
            4
        } else {
            MAX_GOAL_TOTAL_ACTIONS
        };
        let mut plan_summary = String::new();
        let mut runtime_feedback = if snapshot_unavailable {
            Some("The current board evidence is unavailable: the game has not sent a baseline for this scene. Preserve the player's actual question. If it needs live state, say you do not know yet; offer only clearly general information when suitable. Never infer current state from history or perform any action.".into())
        } else if read_only {
            Some("Read-only player request. Answer or suggest in text, keep steps empty, and never claim that a move happened.".into())
        } else if let Some(direction) = one_direction {
            Some(format!("Player authorized exactly one attempt in direction {direction}. Do not substitute another direction. Do not predict execution."))
        } else if automatic_reaction {
            Some(reaction_evidence::feedback(reaction_baseline, &cur_context))
        } else {
            None
        };
        // This is the board passed to the sole planning round, not a digest of
        // an unrelated HUD, revision, or post-planning observation.
        let hint_board = if current_board_hint {
            sokoban_board_rows(&cur_context).map(<[Value]>::to_vec)
        } else {
            None
        };
        let prior_command_outcomes: Vec<Value> = initial_outcomes_checked;
        let mut goal_history = GoalHistory::default();
        let mut goal_memory_ids = HashSet::new();
        let mut recovery = Recovery::default();
        let mut goal_progress = GoalProgress::default();
        let mut idle_rounds = 0usize;
        let mut repeat_failures = 0usize;
        let mut consecutive_stalls = 0usize;
        let mut next_tempo = if max_rounds > 1 {
            ThinkingTempo::OpeningImpulse
        } else {
            ThinkingTempo::FastIntuition
        };
        let mut prestarted: Option<PlanStream> = None;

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
                runtime_feedback: runtime_feedback.clone(),
                in_flight_steps: Vec::new(),
                queried_cold_slices: None,
            };
            let mut plan = plan_turn(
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
                &[],
            )?;
            if read_only {
                read_only_plan(&mut plan, snapshot_unavailable);
            }
            self.store.record_usage(&tenant_id, &plan.usage);
            let queue_steps: Vec<Value> = plan
                .steps
                .iter()
                .enumerate()
                .map(|(i, st)| st.to_queue_step(i))
                .collect();
            self.update_session_progress(&arc_s, my_gen, &cur_context, None, &[]);
            // Publish under the same lock as the generation check. A preview
            // must never return a stale action list or consume an activity ID.
            let seq = {
                let mut s = arc_s.lock().map_err(|_| "session_poisoned".to_string())?;
                goal_activity::accumulate(&mut s.cumulative_usage, &plan.usage);
                if !goal_fence.matches(&s) {
                    return Err("stale_goal_generation_superseded".into());
                }
                s.finish_goal();
                s.record_goal_activity(
                    &self.store,
                    my_gen,
                    &trigger,
                    &plan.intent_summary,
                    &plan.goal_status,
                    None,
                    None,
                    plan.reply_text.clone(),
                    queue_steps.len(),
                    &plan.usage,
                )?
            };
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

        let planner = Arc::new(GoalPlanner {
            fence: goal_fence.clone(),
            store: Arc::clone(&self.store),
            negotiation: Arc::clone(&self.endpoint_negotiation),
            tenant_id: tenant_id.clone(),
            usage: Mutex::new(UsageMetrics::default()),
            ai_override,
            capabilities,
            frozen_scope,
            command: planner_command.clone(),
        });
        let mut verified_actions = UsageMetrics::default();
        let mut goal_ranks = memory_recall::GoalRanks::default();
        for round in 1..=max_rounds {
            if !goal_fence.is_live() {
                final_goal_status = "superseded".to_string();
                break;
            }

            if round > 1 {
                if !goal_fence.refresh_round(
                    &endpoint,
                    &g2a_sid,
                    round,
                    prev_round_dispatched_steps,
                    last_round_base_rev,
                    &mut cur_context,
                )? {
                    final_goal_status = "superseded".to_string();
                    break;
                }
                merge_goal_matched_cold_slices(
                    &mut goal_matched_cold_slices,
                    &cur_context,
                    goal_epoch,
                );
            }
            // The previous queue's verified settlement can advance the revision;
            // a later push or pull was not part of that predicted transition.
            let was_prestarted = prestarted.is_some();
            let mut expired =
                was_prestarted && cur_context["rev"].as_u64() != Some(last_round_base_rev);
            last_round_base_rev = cur_context["rev"].as_u64().unwrap_or(0);
            let round_tempo = next_tempo;
            let round_start_brief = cur_context["state_brief"].clone();
            let round_receipt_start = all_step_receipts.len();
            let mut round_has_complete_receipts = true;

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
            // Both normal and speculative rounds get their own immutable view.
            let round_view = |round,
                              remaining_actions,
                              tempo,
                              consecutive_stalls,
                              plan_summary,
                              runtime_feedback,
                              in_flight_steps| {
                ActiveGoalPromptView {
                    goal_id: goal_id.clone(),
                    objective: objective.clone(),
                    round,
                    max_rounds,
                    max_plan_steps,
                    remaining_actions,
                    tempo,
                    consecutive_stalls,
                    plan_summary,
                    runtime_feedback,
                    in_flight_steps,
                    queried_cold_slices: (!queried_cold_slices.is_empty())
                        .then(|| queried_cold_slices.clone()),
                }
            };
            let stream = if let Some(ready) = prestarted.take() {
                ready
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
                let goal_view = round_view(
                    round,
                    remaining_actions,
                    round_tempo,
                    consecutive_stalls,
                    plan_summary.clone(),
                    runtime_feedback.clone(),
                    Vec::new(),
                );
                let auto_prelaunch_gear2 = !automatic_reaction
                    && round == 1
                    && round_tempo == ThinkingTempo::OpeningImpulse
                    && round < max_rounds
                    // A future round must not send archive evidence from an
                    // earlier authorization snapshot before its state refresh.
                    && extract_allowed_timeline_tags(&cur_context).is_empty();
                planner.spawn(
                    RoundInput {
                        ai: live_ai_round,
                        context: goal_prompt_context(&cur_context, &goal_matched_cold_slices),
                        recalled,
                        receipts: goal_history.snapshot(),
                    },
                    goal_view,
                    auto_prelaunch_gear2,
                    (round < max_rounds).then(|| query_round.clone()),
                )
            };

            let rx = &stream.events;
            rounds_executed = round;
            let mut early_chat_sent_this_round = false;
            let mut deferred_early_reply = None;
            let mut pending_raw_steps: VecDeque<Value> = VecDeque::new();
            let mut waiting_for_branch = 0;
            let mut checking_detour = false;
            let mut steps_closed = false;
            let mut stream_done: Option<Result<PlanOutput, String>> = None;
            let mut dispatched_steps_this_round = 0usize;
            let mut round_interrupted_replan = false;
            let mut round_interrupted_terminal = false;

            // Sub-90ms Non-Blocking Reflex Companion Presence:
            // Fires asynchronously without delaying Step-0 `queue.submit` by even 1 millisecond!
            if round == 1
                && trigger == "player_command"
                && allow_chat
                && !read_only
                && one_direction.is_none()
            {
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

            // A corrective plan can still lose its tail at a checkpoint. Only
            // its settled, uninterrupted Done path may publish the reply.
            let hold_for_settlement = current_board_hint
                || one_direction.is_some()
                || round_tempo == ThinkingTempo::VerifyOnly
                || (round_tempo == ThinkingTempo::DeepReflect && consecutive_stalls > 0);
            let mut handle_early_reply =
                |rt: String, has_steps: bool, deferred: &mut Option<String>| {
                    if was_prestarted || hold_for_settlement || rt.is_empty() {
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
            while !expired {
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
                if (pending_raw_steps.is_empty()
                    || (!steps_closed && pending_raw_steps.len() < waiting_for_branch))
                    && stream_done.is_none()
                {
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

                // Do not admit any model action for this read-only generation,
                // even if an adapter emits Steps before its final plan arrives.
                if read_only {
                    pending_raw_steps.clear();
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
                        && waiting_for_branch == 0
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

                    let chunk_len = raw_chunk.len();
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
                            &planner.capabilities,
                            &planner.frozen_scope,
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
                    if was_prestarted
                        && (cur_context["rev"].as_u64() != Some(last_round_base_rev)
                            || !goal_fence.can_reuse_snapshot(&cur_context))
                    {
                        expired = true;
                        break;
                    }
                    waiting_for_branch = 0;
                    let mut validated_chunk = match validation {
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
                    if let Some(expected) = one_direction {
                        if validated_chunk.len() != 1
                            || validated_chunk[0].args["direction"].as_str() != Some(expected)
                        {
                            final_goal_status = "blocked".into();
                            stalled_goal_reply =
                                Some("没有核实到符合你指定方向的一步，我先不操作。");
                            round_interrupted_terminal = true;
                            break;
                        }
                    }
                    let before_evidence = goal_evidence(
                        &arc_s,
                        &cur_context,
                        &goal_matched_cold_slices,
                        &queried_cold_slices,
                        goal_history.diagnostic_observations,
                    );
                    if goal_progress.repeats_stall(
                        &cur_context["state_brief"],
                        &validated_chunk,
                        &before_evidence,
                    ) {
                        final_goal_status = "blocked".to_string();
                        stalled_goal_reply = Some("这一步在相同条件下已无法推进，我先停下。");
                        round_interrupted_terminal = true;
                        break;
                    }

                    let open = !steps_closed && stream_done.is_none();
                    match recovery.branch(
                        &cur_context["state_brief"],
                        &before_evidence,
                        &validated_chunk,
                        chunk_len < remaining_actions.min(16)
                            && (open || !pending_raw_steps.is_empty()),
                    ) {
                        Branch::Normal => {}
                        Branch::NeedMore => {
                            waiting_for_branch = chunk_len + 1;
                            let Value::Array(raw) = raw_chunk else {
                                unreachable!()
                            };
                            for item in raw.into_iter().rev() {
                                pending_raw_steps.push_front(item);
                            }
                            continue;
                        }
                        Branch::Repeated => {
                            repeat_failures += 1;
                            if repeat_failures >= 2 || round == max_rounds {
                                final_goal_status = "blocked".to_string();
                                stalled_goal_reply = Some("同样的路线已经失败，我先停下。");
                                round_interrupted_terminal = true;
                                break;
                            }
                            consecutive_stalls += 1;
                            next_tempo = ThinkingTempo::DeepReflect;
                            runtime_feedback = Some(
                                "相同条件下重提了失败路线，重复批次未下发。请在失败处或之前换一种做法，不能只修改后续步骤。".to_string(),
                            );
                            round_interrupted_replan = true;
                            break;
                        }
                        Branch::Checkpoint(through) => {
                            goal_recovery::defer_tail(
                                &mut validated_chunk,
                                through,
                                &mut pending_raw_steps,
                            );
                            // Keep the guard through the dependent tail, even
                            // after the detour changes the current scene.
                            checking_detour = true;
                        }
                    }

                    let chunk_queue_steps: Vec<Value> = validated_chunk
                        .iter()
                        .enumerate()
                        .map(|(i, st)| st.to_queue_step(i))
                        .collect();

                    // Only a completed plan's final batch can fund a look-ahead.
                    if pending_raw_steps.is_empty()
                        && !checking_detour
                        && prestarted.is_none()
                        && chunk_queue_steps.len() >= 3
                        && round < max_rounds
                        && remaining_actions > chunk_queue_steps.len()
                        && extract_allowed_timeline_tags(&cur_context).is_empty()
                    {
                        if let Some(fin_p) = stream.tail_plan(&stream_done)? {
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
                            if goal_fence.can_reuse_snapshot(&cur_context) {
                                let la_view = round_view(
                                    round + 1,
                                    remaining_actions - chunk_queue_steps.len(),
                                    ThinkingTempo::FastIntuition,
                                    0,
                                    fin_p.plan_summary.clone(),
                                    Some(
                                        "前一批步骤尚未确认，请仅提出前置条件已经成立的后续步骤。"
                                            .to_owned(),
                                    ),
                                    chunk_queue_steps.clone(),
                                );
                                prestarted = Some(planner.spawn(
                                    RoundInput {
                                        ai: self.current_ai_config(),
                                        context: goal_prompt_context(
                                            &cur_context,
                                            &goal_matched_cold_slices,
                                        ),
                                        recalled: la_recalled,
                                        receipts: goal_history.snapshot(),
                                    },
                                    la_view,
                                    false,
                                    None,
                                ));
                            }
                        }
                    }

                    let qid = format!("Q-{}", &id().map_err(|e| e.to_string())?[..12]);
                    let intent_label = if !last_intent_summary.is_empty() {
                        last_intent_summary.clone()
                    } else {
                        objective.chars().take(120).collect()
                    };
                    let mut queue_payload = json!({
                        "queue_id": qid,
                        "epoch": cur_context["epoch"].as_i64().unwrap_or(1),
                        "based_on_rev": cur_context["rev"].as_i64().unwrap_or(0),
                        "trigger": trigger,
                        "supersedes": round == 1 && dispatched_steps_this_round == 0 && trigger == "player_command",
                        "intent_summary": intent_label,
                        "steps": chunk_queue_steps,
                    });
                    if let Some(window) = &action_window {
                        queue_payload["mot_action_window"] = json!(window);
                    }
                    if !goal_fence
                        .set_queue(qid.clone(), was_prestarted.then_some(last_round_base_rev))
                    {
                        if was_prestarted && goal_fence.is_live() {
                            expired = true;
                            break;
                        }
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
                    let wrong_queue = receipt
                        .as_ref()
                        .is_ok_and(|r| !goal_history::matches_submission(r, &qid, &slot_id));
                    let cancelled = !wrong_queue
                        && receipt
                            .as_ref()
                            .is_ok_and(|r| r["queue_state"] == "cancelled");
                    let Some(resident_rev) = goal_fence.settle_queue(cancelled) else {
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
                    };
                    match receipt {
                        Ok(_) if wrong_queue => {
                            // Transport correlation alone cannot attribute a different
                            // queue's cancellation, scene, or effects to this submission.
                            all_submitted_steps.extend(chunk_queue_steps);
                            last_queue_state = Some("unverified".to_owned());
                            final_goal_status = "blocked".to_owned();
                            last_reply_text = None;
                            fallback_intermediate_reply = None;
                            stalled_goal_reply = (trigger == "player_command")
                                .then_some("无法核对这批动作的回执，我先停下。");
                            round_interrupted_terminal = true;
                            break;
                        }
                        Ok(receipt) => {
                            let qstate = receipt["queue_state"]
                                .as_str()
                                .unwrap_or("unverified")
                                .to_string();
                            let pre_brief = cur_context["state_brief"].clone();
                            let latest_ctx = &receipt["latest_context"];
                            if latest_ctx["epoch"]
                                .as_u64()
                                .is_some_and(|ep| ep != goal_epoch)
                            {
                                self.update_session_progress(&arc_s, my_gen, latest_ctx, None, &[]);
                                final_goal_status = "superseded".to_string();
                                round_interrupted_terminal = true;
                                break;
                            }
                            if let Some(rows) = receipt["step_receipts"].as_array() {
                                all_step_receipts.extend(rows.iter().cloned());
                            }
                            let (settlement, chunk_outcomes) = goal_history.record(
                                &receipt,
                                &validated_chunk,
                                round,
                                &cur_context,
                                resident_rev,
                            );
                            let settled = settlement == Settlement::Complete;
                            round_has_complete_receipts &= settled;
                            remaining_actions =
                                remaining_actions.saturating_sub(chunk_queue_steps.len());
                            dispatched_steps_this_round += chunk_queue_steps.len();
                            all_submitted_steps.extend(chunk_queue_steps);
                            last_round_base_rev =
                                latest_ctx["rev"].as_u64().unwrap_or(last_round_base_rev);
                            if settlement == Settlement::Unverified {
                                // Preserve the raw audit trail and action cost, but never
                                // continue this stream or replay an uncertain submission.
                                last_queue_state = Some("unverified".to_owned());
                                last_reply_text = None;
                                fallback_intermediate_reply = None;
                                if round < max_rounds
                                    && matches!(qstate.as_str(), "completed" | "failed" | "aborted")
                                {
                                    max_plan_steps = 0;
                                    next_tempo = ThinkingTempo::VerifyOnly;
                                    runtime_feedback = Some("上一批动作已提交但回执无法核实。只按当前局势核验，不得重发动作；缺少依据时请说明并停止。".to_owned());
                                    round_interrupted_replan = true;
                                } else {
                                    final_goal_status = "blocked".to_owned();
                                    stalled_goal_reply = (trigger == "player_command")
                                        .then_some("无法核对这批动作的回执，我先停下。");
                                    round_interrupted_terminal = true;
                                }
                                break;
                            }
                            last_queue_state = Some(qstate);
                            merge_goal_matched_cold_slices(
                                &mut goal_matched_cold_slices,
                                latest_ctx,
                                goal_epoch,
                            );
                            cur_context = latest_ctx.clone();
                            if let Some(primary_tl) =
                                extract_allowed_timeline_tags(latest_ctx).first()
                            {
                                for text in chunk_outcomes
                                    .iter()
                                    .filter_map(goal_history::outcome_memory)
                                {
                                    // An archive failure cannot undo an accepted action
                                    // or turn its receipt into a retryable submission error.
                                    match self.store.append_memory_with_id(
                                        &namespace, &tenant_id, &player_id, &slot_id, goal_epoch,
                                        primary_tl, "outcome", &text,
                                    ) {
                                        Ok(Some(id)) => { goal_memory_ids.insert(id); }
                                        Ok(None) => {}
                                        Err(error) => eprintln!("[mot-providerd] provider_outcome_memory_write_failed: {error}"),
                                    }
                                }
                            }
                            self.update_session_progress(
                                &arc_s,
                                my_gen,
                                &cur_context,
                                None,
                                &chunk_outcomes,
                            );

                            if let Some(expected) = one_direction {
                                // The user's single attempt is spent. Relay acknowledgements
                                // or a completed collision animation are not a move.
                                let (moved, reply) =
                                    single_step_outcome(expected, chunk_outcomes.first());
                                final_goal_status =
                                    if moved { "completed" } else { "blocked" }.into();
                                last_reply_text = None;
                                fallback_intermediate_reply = None;
                                stalled_goal_reply = Some(reply);
                                round_interrupted_terminal = true;
                                break;
                            }

                            if let Settlement::FailedAt(index) = settlement {
                                if round == max_rounds {
                                    final_goal_status = "blocked".to_string();
                                    last_reply_text = None;
                                    fallback_intermediate_reply = None;
                                    stalled_goal_reply = (trigger == "player_command")
                                        .then_some("这批动作没有完成，我先停下。");
                                    round_interrupted_terminal = true;
                                    break;
                                }
                                consecutive_stalls += 1;
                                next_tempo = ThinkingTempo::DeepReflect;
                                recovery.remember(
                                    pre_brief,
                                    before_evidence,
                                    &validated_chunk[..=index],
                                );
                                runtime_feedback = Some(goal_recovery::feedback(index));
                                round_interrupted_replan = true;
                                break;
                            }

                            let after_evidence = goal_evidence(
                                &arc_s,
                                &cur_context,
                                &goal_matched_cold_slices,
                                &queried_cold_slices,
                                goal_history.diagnostic_observations,
                            );
                            let stall = goal_progress.record_settlement(
                                pre_brief,
                                &validated_chunk,
                                &cur_context["state_brief"],
                                before_evidence,
                                &after_evidence,
                                &chunk_outcomes,
                            );
                            let stall = stall.or_else(|| {
                                goal_recovery::checkpoint_feedback(checking_detour, &chunk_outcomes)
                            });
                            if let Some(feedback) = stall {
                                consecutive_stalls += 1;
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
                            consecutive_stalls = 0;
                        }
                        Err(err_obj) => {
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
            // Done may contain only text, a memory note or a query. Do not
            // publish those either, nor silently buy a replacement model call.
            if expired
                || (was_prestarted
                    && !round_interrupted_terminal
                    && !round_interrupted_replan
                    && !goal_fence.can_reuse_snapshot(&cur_context))
            {
                prestarted = None;
                fallback_intermediate_reply = None;
                if round == max_rounds {
                    final_goal_status = "blocked".to_string();
                    break;
                }
                next_tempo = ThinkingTempo::FastIntuition;
                runtime_feedback =
                    Some("预规划期间局势已更新。请根据最新局面和已核实的回执重新判断。".to_owned());
                continue;
            }
            if round_interrupted_terminal || round_interrupted_replan {
                // Retire this consumer before waiting for a refresh or delivery.
                drop(stream);
                prestarted = None;
                if round_interrupted_terminal {
                    break;
                }
                idle_rounds = 0;
                continue;
            }
            if !goal_fence.is_live() {
                final_goal_status = "superseded".to_string();
                break;
            }

            // Harvest Gear-2 stream if Round 1 (OpeningImpulse) pre-launched it while steps were animating!
            if prestarted.is_none() {
                prestarted = stream.take_handoff()?;
            }

            // Stream finished cleanly and all streamed steps of this round settled without friction!
            let mut plan = match stream_done
                .unwrap_or_else(|| Err("ai_stream_incomplete".to_string()))
            {
                Ok(p) => p,
                Err(err) => {
                    prestarted = None;
                    if dispatched_steps_this_round > 0 && round < max_rounds {
                        // Partial streamed steps already made progress before stream glitch: continue cleanly!
                        next_tempo = ThinkingTempo::FastIntuition;
                        runtime_feedback = Some(
                            "流式规划中断，部分动作已提交。请核对回执与最新 state_brief，避免重复执行。"
                                .to_string(),
                        );
                        continue;
                    }
                    // Return one explicit failed receipt for already delivered
                    // desktop actions. Do not publish a second zero-use failure
                    // in the autonomous caller, or echo a stale success reply.
                    if verified_actions.billable_calls > 0 {
                        final_goal_status = "failed".into();
                        last_reply_text = None;
                        fallback_intermediate_reply = None;
                        stalled_goal_reply =
                            (!automatic_reaction).then_some("后续推理失败，已执行的动作不会重试。");
                        break;
                    }
                    if !automatic_reaction && allow_chat && goal_fence.is_live() {
                        let short_e: String = err.chars().take(160).collect();
                        let msg = format!("⚠️ 后置 AI 推理请求失败：{short_e}");
                        let _ = self.deliver_chat(&endpoint, &g2a_sid, "player_only", &msg);
                    }
                    return Err(err);
                }
            };

            if read_only {
                read_only_plan(&mut plan, snapshot_unavailable);
            }
            if let Some(used_board) = hint_board.as_deref() {
                // Finish with one reply, choosing the text just before sending.
                // Never publish or memorize the draft if its board changed.
                let (text, expired) = {
                    let session = arc_s.lock().map_err(|_| "session_poisoned".to_string())?;
                    if !goal_fence.matches(&session) {
                        final_goal_status = "superseded".into();
                        break;
                    }
                    match session.context().and_then(sokoban_board_rows) {
                        Some(current) if current == used_board => (
                            plan.reply_text
                                .as_deref()
                                .unwrap_or("这次没能给出可靠的棋盘提示。"),
                            false,
                        ),
                        Some(_) => (STALE_SOKOBAN_HINT, true),
                        None => ("我无法确认当前棋盘，刚才的提示不再适用。", true),
                    }
                };
                // Do not hold the session lock across the Hub's chat RPC.
                let delivered = allow_chat
                    && goal_fence.is_live()
                    && self.deliver_chat(&endpoint, &g2a_sid, "player_only", text);
                if delivered {
                    chat_deliveries.any_delivered = true;
                    chat_deliveries.delivered_reply = Some(text.to_owned());
                }
                let status = if expired {
                    "blocked"
                } else {
                    plan.goal_status.as_str()
                };
                final_goal_status = status.to_owned();
                last_intent_summary = if expired {
                    "current_board_changed".into()
                } else {
                    plan.intent_summary
                };
                last_reply_text = Some(text.to_owned());
                break;
            }
            if self.store.billing.is_some()
                && dispatched_steps_this_round > 0
                && round_has_complete_receipts
                && !arc_s
                    .lock()
                    .map_err(|_| "session_poisoned")?
                    .checkpoint_actions(
                        &self.store,
                        &goal_fence,
                        &mut verified_actions,
                        &plan.usage,
                    )?
            {
                final_goal_status = "superseded".into();
                break;
            }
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

            if one_direction.is_some() {
                // No correlated game receipt means the model's final prose
                // cannot be used as a success message for a requested move.
                final_goal_status = "blocked".into();
                stalled_goal_reply = Some("没有核实到这一步的游戏结果，我先停下。");
                break;
            }
            plan_summary = plan.plan_summary.clone();
            last_intent_summary = plan.intent_summary.clone();
            if plan.goal_status == "blocked" {
                // An unpublished earlier draft is not an answer to a blocked goal.
                fallback_intermediate_reply = None;
            }
            let is_silent_intermediate_round = dispatched_steps_this_round == 0
                && plan.steps.is_empty()
                && plan.goal_status == "continue"
                && round < max_rounds
                && (!plan.context_queries.is_empty()
                    || round_tempo == ThinkingTempo::OpeningImpulse);
            let suppress_confirmation = hold_for_settlement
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
                        prestarted = None;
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
                        prestarted = None;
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
                    "请用最新 state_brief 和回执核验目标，不要把已提交当成已达成。若已达成请返回 reply_text=null, steps=[], goal_status='completed'；否则只继续有依据的步骤。".to_string(),
                );
            } else if plan.goal_status == "blocked" {
                final_goal_status = "blocked".to_string();
                break;
            } else {
                next_tempo = ThinkingTempo::FastIntuition;
                runtime_feedback = Some(
                    "请根据回执和最新 state_brief 确认哪些动作生效、哪些仍受阻，只继续有依据的剩余步骤。".to_string(),
                );
            }
        }

        drop(prestarted);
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
        let aggregate_usage = {
            let mut s = arc_s.lock().map_err(|_| "session_poisoned".to_string())?;
            let usage = if final_goal_status == "failed" {
                verified_actions
            } else {
                planner
                    .usage
                    .lock()
                    .map_err(|_| "goal_usage_poisoned")?
                    .clone()
            };
            if !goal_fence.matches(&s) {
                final_goal_status = "superseded".to_string();
                last_reply_text = None;
            } else {
                s.finish_goal();
                if trigger == "player_command" {
                    if let Some(reply) = chat_deliveries.delivered_reply.as_deref() {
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
            if rounds_executed > 0 {
                last_activity_seq = s.record_goal_activity(
                    &self.store,
                    my_gen,
                    &trigger,
                    &last_intent_summary,
                    &final_goal_status,
                    last_queue_id.clone(),
                    last_queue_state.clone(),
                    last_reply_text.clone(),
                    all_submitted_steps.len(),
                    &usage,
                )?;
            }
            usage
        };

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

    fn spawn_deliver_chat(
        &self,
        fence: &GoalFence,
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
                    if stopped {
                        let event_id = ev["event_id"].as_str().unwrap_or("").trim();
                        if !event_id.is_empty() && !s.reaction.remember_stop_event(event_id) {
                            // A retransmitted Stop must not invalidate a newer explicit command.
                            return;
                        }
                    }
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
                        s.slot_id.clone(),
                        q,
                        s.goal_generation,
                        s.memory_epoch,
                    ))
                };
                if let Some((endpoint, sid, slot_id, q, generation, epoch)) = pending {
                    let arc_s_confirm = Arc::clone(&arc_s);
                    let svc = Arc::clone(self);
                    std::thread::spawn(move || {
                        let flight = ConfirmationFlightGuard {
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
                            if fence.is_live()
                                && goal_history::matches_submission(
                                    &receipt,
                                    &flight.queue_id,
                                    &slot_id,
                                )
                            {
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
mod goal_replan_tests;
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
                "slot_id": "s1", "epoch": 2, "rev": 7, "state_brief": {"phase": 1},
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
                            "queue_id": frame["body"]["payload"]["queue_id"],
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
        let steps = [crate::provider::PlannedStep {
            method_id: "#01".into(),
            actor: "companion".into(),
            args: json!({}),
        }];
        let complete = |state: &str, effect: Value| {
            goal_flow::has_complete_receipts(
                &[json!({
                    "step_index":0, "method_id":"#01", "actor":"companion",
                    "state":state, "effect_summary":effect,
                })],
                &steps,
            )
        };
        assert!(complete(
            "succeeded",
            json!({"changed":false,"error":"diagnostic"})
        ));
        assert!(!complete("failed", json!({})));
        assert!(!complete("cancelled", Value::Null));
        assert!(!complete("aborted", Value::Null));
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
            action_window_negotiated: false,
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
            commands: Default::default(),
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
            let lookup = scope.spawn(|| round.prefetch(&[spec.clone(), spec.clone()], || true));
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

// Restrict only unambiguous, standalone directional one-step commands.
// Questions, conditional instructions and ordinary multi-step plans are untouched.
fn single_direction_step(text: &str) -> Option<&'static str> {
    let line = text
        .trim()
        .trim_end_matches(['。', '.', '！', '!'])
        .trim_end();
    let line = line.strip_prefix("请").unwrap_or(line).trim_start();
    if let Some(body) = line.strip_prefix(['向', '往']) {
        let mut parts = body.chars();
        let direction = match parts.next()? {
            '上' => "up",
            '下' => "down",
            '左' => "left",
            '右' => "right",
            _ => return None,
        };
        return matches!(
            parts.as_str(),
            "走一步"
                | "移动一步"
                | "推箱子一步"
                | "推一步"
                | "一步"
                | "走一格"
                | "移动一格"
                | "推箱子一格"
                | "推一格"
                | "一格"
        )
        .then_some(direction);
    }
    let lower = line.to_ascii_lowercase();
    let body = lower.strip_prefix("please ").unwrap_or(&lower);
    ["up", "down", "left", "right"]
        .into_iter()
        .find(|direction| {
            body == format!("move {direction} one step")
                || body == format!("move one step {direction}")
        })
}

fn single_step_outcome(expected: &str, row: Option<&Value>) -> (bool, &'static str) {
    let unknown = (false, "未能核实这一步是否移动，我没有尝试其他方向。");
    let Some(row) = row else { return unknown };
    if row["state"] == "failed" {
        return (false, "游戏拒绝了这一步，我没有尝试其他方向。");
    }
    let effect = &row["effect_summary"];
    if row["state"] != "succeeded" {
        return unknown;
    }
    if goal_flow::soft_blocked(effect) {
        return (
            false,
            match effect["reason"].as_str() {
                Some("wall_collision") => "这一步撞墙，没走成。我没有尝试其他方向。",
                Some("box_blocked") => "箱子挡住了，这一步没走成。我没有尝试其他方向。",
                _ => "游戏回执显示这一步没走成，我没有尝试其他方向。",
            },
        );
    }
    if effect["moved"] == true && effect["direction"].as_str() == Some(expected) {
        return (true, "游戏回执已确认：按指定方向走了一步。");
    }
    unknown
}

const STALE_SOKOBAN_HINT: &str = "棋盘刚变了，刚才的提示不再适用。请再问一次，我会按新棋盘判断。";

fn current_sokoban_hint(text: &str) -> bool {
    let line = text
        .trim()
        .trim_end_matches(['？', '?', '。', '.', '！', '!'])
        .trim_end();
    let line = line.strip_prefix("请").unwrap_or(line).trim_start();
    matches!(
        line,
        "现在下一步怎么走"
            | "现在下一步该怎么走"
            | "现在该怎么走"
            | "根据当前棋盘下一步怎么走"
            | "现在这一步怎么走"
    ) || matches!(
        line.to_ascii_lowercase().as_str(),
        "what's my next move on this board" | "what should i do next on this board"
    )
}

fn sokoban_board_rows(context: &Value) -> Option<&[Value]> {
    let game = &context["state_brief"]["sokoban"];
    if game["format"] != "sokoban/ascii-v1" {
        return None;
    }
    let rows = game["board"].as_array()?;
    (!rows.is_empty()
        && rows.len() <= 128
        && rows.iter().all(|r| {
            r.as_str()
                .is_some_and(|line| !line.is_empty() && line.len() <= 128)
        }))
    .then_some(rows.as_slice())
}

const ACTION_WINDOW_EXTENSION: &str = "org.mot.companion.action-window.v1";

fn read_only_plan(plan: &mut PlanOutput, snapshot_unavailable: bool) {
    // All callable methods are excluded from the planning view and steps may
    // not escape through a preview, either. A bad model response gets an
    // honest acknowledgement rather than an action or a false receipt.
    plan.steps.clear();
    if snapshot_unavailable && plan.reply_text.is_none() {
        plan.intent_summary = "current_snapshot_unavailable".into();
        plan.reply_text = Some("我还没有收到当前棋盘，暂时无法判断。".into());
    } else if plan.goal_status == "blocked" && plan.reply_text.is_none() {
        plan.intent_summary = "player_read_only".into();
        plan.reply_text = Some("这轮没有替你操作。刚才没能给出可靠的提示。".into());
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
