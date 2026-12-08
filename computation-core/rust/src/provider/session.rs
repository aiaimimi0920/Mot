use crate::id;
use crate::provider::llm::{
    plan_turn, plan_turn_live, sanitize_and_validate_steps, verify_ai_connectivity,
    warm_up_ai_endpoint_async, ActiveGoalPromptView, AiEndpointConfig, StreamPlanEvent,
    ThinkingTempo,
};
use crate::provider::store::ProviderStore;
use crate::provider::transport::{CoreEndpoint, RelayBridge};
use crate::provider::{now_ms, ActivityRecord, PlanOutput, ProviderConfig, UsageMetrics};
use g2a_origin::jcs;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};

const MAX_GOAL_ROUNDS: usize = 32;
const MAX_GOAL_TOTAL_ACTIONS: usize = 160;
const MAX_PLAN_STEPS_PER_ROUND: usize = 32;
const MAX_PREWARM_CACHE_ENTRIES: usize = 16;
const SETTINGS_KEY_AI_CONFIG: &str = "ai_endpoint_config";

struct PrewarmInner {
    events: Vec<StreamPlanEvent>,
    finished: bool,
    failed: bool,
    usage_billed: bool,
}

struct SharedPrewarmStream {
    inner: Mutex<PrewarmInner>,
    cv: Condvar,
}

type PrewarmCache = (VecDeque<String>, HashMap<String, Arc<SharedPrewarmStream>>);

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
    pub state: String, // "active" | "suspended" | "closed"
    pub latest_context: Option<Value>,
    pub last_reacted_key: Option<(u64, u64, String)>,
    pub goal_generation: u64,
    pub active_goal_objective: Option<String>,
    pub active_goal_round: usize,
    pub pending_confirmation_queue: Option<Value>,
    pub recent_outcomes: VecDeque<Value>,
    pub activities: VecDeque<ActivityRecord>,
    pub next_activity_seq: u64,
    pub cumulative_usage: UsageMetrics,
    pub created_ms: u64,
    pub updated_ms: u64,
}

impl ProviderSession {
    pub fn summary_json(&self) -> Value {
        let (ep, rev) = self
            .latest_context
            .as_ref()
            .map(|c| {
                (
                    c["epoch"].as_u64().unwrap_or(0),
                    c["rev"].as_u64().unwrap_or(0),
                )
            })
            .unwrap_or((0, 0));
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
    runtime_ai: RwLock<Option<AiEndpointConfig>>,
    runtime_planner_mode: RwLock<String>,
    sessions: RwLock<HashMap<String, Arc<Mutex<ProviderSession>>>>,
    g2a_index: RwLock<HashMap<String, String>>,
    prewarm_cache: Arc<Mutex<PrewarmCache>>,
    prewarm_busy: Arc<AtomicBool>,
}

impl ProviderService {
    pub fn new(config: ProviderConfig) -> Result<Arc<Self>, String> {
        let store = Arc::new(ProviderStore::open(&config.db_path)?);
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
        if let Some(w_cfg) = warm_persisted_ai {
            warm_up_ai_endpoint_async(w_cfg);
        }
        let initial_planner = config.planner_mode.clone();
        let svc = Arc::new(Self {
            config,
            store,
            relay: relay.clone(),
            runtime_ai: RwLock::new(initial_ai),
            runtime_planner_mode: RwLock::new(initial_planner),
            sessions: RwLock::new(HashMap::new()),
            g2a_index: RwLock::new(HashMap::new()),
            prewarm_cache: Arc::new(Mutex::new((VecDeque::new(), HashMap::new()))),
            prewarm_busy: Arc::new(AtomicBool::new(false)),
        });
        let weak = Arc::downgrade(&svc);
        relay.set_event_callback(Arc::new(move |hub_id, ev| {
            if let Some(strong) = weak.upgrade() {
                strong.handle_hub_event(&hub_id, ev);
            }
        }));
        Ok(svc)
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
                    verify_ai_connectivity(&next_cfg)?;
                } else {
                    warm_up_ai_endpoint_async(next_cfg.clone());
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

    pub fn info_json(&self) -> Value {
        let active_count = self.sessions.read().map(|m| m.len()).unwrap_or(0);
        let live_ai = self.current_ai_config();
        let live_planner = self.current_planner_mode();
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
        let scope_digest = auth_res["scope_digest"]
            .as_str()
            .unwrap_or("")
            .to_string();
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
            state: "active".to_string(),
            latest_context: initial_ctx,
            last_reacted_key: None,
            goal_generation: 0,
            active_goal_objective: None,
            active_goal_round: 0,
            pending_confirmation_queue: None,
            recent_outcomes: VecDeque::new(),
            activities: VecDeque::new(),
            next_activity_seq: 1,
            cumulative_usage: UsageMetrics::default(),
            created_ms: ts,
            updated_ms: ts,
        };
        let prewarm_input = if self.config.ai.is_none()
            && sess.auto_submit
            && sess.tenant_id != "cli-local"
        {
            sess.latest_context.clone().map(|ctx| {
                (
                    sess.planner_mode.clone(),
                    sess.ai_override.clone(),
                    sess.capabilities.clone(),
                    sess.frozen_scope.clone(),
                    sess.namespace.clone(),
                    ctx,
                )
            })
        } else {
            None
        };
        let summary = sess.summary_json();
        let arc_sess = Arc::new(Mutex::new(sess));

        if let Ok(mut map) = self.sessions.write() {
            map.insert(provider_session_id.clone(), arc_sess);
        }
        if let Ok(mut idx) = self.g2a_index.write() {
            idx.insert(g2a_session_id, provider_session_id);
        }
        if let Some((pm, aio, caps, scope, ns, ctx)) = prewarm_input {
            self.maybe_spawn_board_prewarm(pm, aio, caps, scope, ns, ctx, 700);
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
        s.state = new_state.to_string();
        if new_state != "active" {
            s.goal_generation += 1;
            s.active_goal_objective = None;
            s.active_goal_round = 0;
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
            s.goal_generation += 1;
            s.active_goal_objective = None;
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
    /// 1. SSE token streaming fires `chat.send` the instant `reply_text` finishes streaming (before `steps` finishes!).
    /// 2. Fast-Intuition micro-batches (`1..4` steps, low reasoning effort) get the character moving immediately.
    /// 3. Parallel Lookahead Thread overlaps Round `r+1` AI thinking concurrently with Round `r` game animation!
    /// 4. Automatic Deep-Reflect mode (`1..8` steps + playful companion banter) activates only when friction/collision occurs.
    pub fn invoke_session(&self, provider_session_id: &str, req: Value) -> Result<Value, String> {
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
            s.goal_generation += 1;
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

        let objective = command_override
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

        let auto_submit = req["auto_submit"].as_bool().unwrap_or(default_auto_submit);
        let max_rounds = req["max_rounds"]
            .as_u64()
            .map(|n| (n as usize).clamp(1, 48))
            .unwrap_or(if auto_submit { MAX_GOAL_ROUNDS } else { 1 });

        let live_ai = self.current_ai_config();
        if ai_override.is_none() && live_ai.is_none() {
            let notice = "⚠️ 服务商伴玩智能体保持 100% 规则中立（内置零具体游戏规则），尚未连接后置 AI 推理服务（组件 6）。请先在本地商业化聚合平台 (http://127.0.0.1:19300) 填写后置 AI 端点与 API Key。";
            if auto_submit && frozen_scope["allow_chat"].as_bool() == Some(true) {
                let _ = self.deliver_chat(&endpoint, &g2a_sid, "player_only", notice);
            }
            return Err(
                "ai_endpoint_not_configured: 请先在商业化聚合平台配置后置 AI 推理端点与 API Key"
                    .to_string(),
            );
        }

        let goal_id = format!("goal-{}", &id().map_err(|e| e.to_string())?[..12]);
        let goal_epoch = cur_context["epoch"].as_u64().unwrap_or(0);
        let allow_chat = frozen_scope["allow_chat"].as_bool() == Some(true);

        if let Ok(mut s) = arc_s.lock() {
            if s.goal_generation == my_gen {
                s.active_goal_objective = Some(objective.clone());
                s.active_goal_round = 1;
            }
        }

        let mut remaining_actions = MAX_GOAL_TOTAL_ACTIONS;
        let mut plan_summary = String::new();
        let mut runtime_feedback: Option<String> = None;
        let mut goal_outcomes: Vec<Value> = initial_outcomes;
        let mut failed_fingerprints: HashSet<String> = HashSet::new();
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
        let mut chat_handles: Vec<std::thread::JoinHandle<bool>> = Vec::new();
        let mut all_submitted_steps: Vec<Value> = Vec::new();
        let mut all_step_receipts: Vec<Value> = Vec::new();
        let mut last_queue_id: Option<String> = None;
        let mut last_queue_state: Option<String> = None;
        let mut last_intent_summary = String::new();
        let mut last_reply_text: Option<String> = None;
        let mut last_delivered_chat: Option<String> = None;
        let mut any_chat_delivered = false;
        let mut last_activity_seq: u64 = 0;
        let mut rounds_executed = 0usize;
        let mut final_goal_status = "continue".to_string();
        let mut last_round_base_rev = cur_context["rev"].as_u64().unwrap_or(0);

        if !auto_submit {
            let recalled = self.store.recall_recent(&namespace, 4);
            let live_ai_once = self.current_ai_config();
            let goal_view = ActiveGoalPromptView {
                goal_id: goal_id.clone(),
                objective: objective.clone(),
                round: 1,
                max_rounds: 1,
                max_plan_steps: MAX_PLAN_STEPS_PER_ROUND,
                remaining_actions,
                tempo: ThinkingTempo::FastIntuition,
                consecutive_stalls: 0,
                plan_summary: String::new(),
                runtime_feedback: None,
                in_flight_steps: Vec::new(),
            };
            let recent_tail: Vec<Value> = goal_outcomes
                .iter()
                .rev()
                .take(6)
                .cloned()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            let plan = match plan_turn(
                &planner_mode,
                live_ai_once.as_ref(),
                ai_override.as_ref(),
                &capabilities,
                &frozen_scope,
                &cur_context,
                Some(&goal_view),
                Some(objective.as_str()),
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
            self.update_session_progress(&arc_s, &cur_context, None, &[]);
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

        for round in 1..=max_rounds {
            if !self.is_goal_still_live(&arc_s, my_gen) {
                final_goal_status = "superseded".to_string();
                break;
            }

            if round > 1 {
                if let Ok(s) = arc_s.lock() {
                    if let Some(pushed) = &s.latest_context {
                        let p_ep = pushed["epoch"].as_u64().unwrap_or(0);
                        let p_rev = pushed["rev"].as_u64().unwrap_or(0);
                        if p_ep != goal_epoch
                            || p_rev > cur_context["rev"].as_u64().unwrap_or(0)
                        {
                            cur_context = pushed.clone();
                        }
                    }
                }
                if cur_context["epoch"].as_u64().unwrap_or(0) == goal_epoch
                    && cur_context["rev"].as_u64().unwrap_or(0) <= last_round_base_rev
                {
                    if let Ok(fresh) =
                        endpoint.call_core("context.pull", Some(&g2a_sid), json!({}))
                    {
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
                    s.latest_context = Some(cur_context.clone());
                    s.active_goal_round = round;
                }
            }
            last_round_base_rev = cur_context["rev"].as_u64().unwrap_or(0);
            let round_tempo = next_tempo;

            let (rx, was_prestarted, gear2_slot) = if let Some(pre_rx) = prestarted_stream_rx.take()
            {
                (pre_rx, true, Arc::new(Mutex::new(None)))
            } else if round == 1 && is_holistic_completion_command(&objective) {
                if let Some(pw_rx) = self.try_attach_board_prewarm(
                    &frozen_scope,
                    &cur_context,
                    &tenant_id,
                    &shared_usage,
                ) {
                    (pw_rx, false, Arc::new(Mutex::new(None)))
                } else {
                    let recalled = self.store.recall_recent(&namespace, 4);
                    let live_ai_round = self.current_ai_config();
                    let goal_view = ActiveGoalPromptView {
                        goal_id: goal_id.clone(),
                        objective: objective.clone(),
                        round,
                        max_rounds,
                        max_plan_steps: MAX_PLAN_STEPS_PER_ROUND,
                        remaining_actions,
                        tempo: round_tempo,
                        consecutive_stalls,
                        plan_summary: plan_summary.clone(),
                        runtime_feedback: runtime_feedback.clone(),
                        in_flight_steps: Vec::new(),
                    };
                    let recent_tail: Vec<Value> = goal_outcomes
                        .iter()
                        .rev()
                        .take(6)
                        .cloned()
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect();
                    let auto_prelaunch_gear2 =
                        round_tempo == ThinkingTempo::OpeningImpulse && round < max_rounds;
                    let (fresh_rx, g2_slot) = spawn_live_plan_stream(
                        Arc::clone(&self.store),
                        tenant_id.clone(),
                        Arc::clone(&shared_usage),
                        planner_mode.clone(),
                        live_ai_round,
                        ai_override.clone(),
                        capabilities.clone(),
                        frozen_scope.clone(),
                        cur_context.clone(),
                        goal_view,
                        objective.clone(),
                        recalled,
                        recent_tail,
                        auto_prelaunch_gear2,
                    );
                    (fresh_rx, false, g2_slot)
                }
            } else {
                let recalled = self.store.recall_recent(&namespace, 4);
                let live_ai_round = self.current_ai_config();
                let goal_view = ActiveGoalPromptView {
                    goal_id: goal_id.clone(),
                    objective: objective.clone(),
                    round,
                    max_rounds,
                    max_plan_steps: MAX_PLAN_STEPS_PER_ROUND,
                    remaining_actions,
                    tempo: round_tempo,
                    consecutive_stalls,
                    plan_summary: plan_summary.clone(),
                    runtime_feedback: runtime_feedback.clone(),
                    in_flight_steps: Vec::new(),
                };
                let recent_tail: Vec<Value> = goal_outcomes
                    .iter()
                    .rev()
                    .take(6)
                    .cloned()
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();

                let auto_prelaunch_gear2 = round == 1
                    && round_tempo == ThinkingTempo::OpeningImpulse
                    && round < max_rounds;
                let (fresh_rx, g2_slot) = spawn_live_plan_stream(
                    Arc::clone(&self.store),
                    tenant_id.clone(),
                    Arc::clone(&shared_usage),
                    planner_mode.clone(),
                    live_ai_round,
                    ai_override.clone(),
                    capabilities.clone(),
                    frozen_scope.clone(),
                    cur_context.clone(),
                    goal_view,
                    objective.clone(),
                    recalled,
                    recent_tail,
                    auto_prelaunch_gear2,
                );
                (fresh_rx, false, g2_slot)
            };

            rounds_executed = round;
            let mut early_chat_sent_this_round = false;
            let mut pending_raw_steps: VecDeque<Value> = VecDeque::new();
            let mut stream_done: Option<Result<PlanOutput, String>> = None;
            let mut dispatched_steps_this_round = 0usize;
            let mut round_interrupted_replan = false;
            let mut round_interrupted_terminal = false;

            // Sub-90ms Non-Blocking Reflex Companion Presence:
            // Fires asynchronously without delaying Step-0 `queue.submit` by even 1 millisecond!
            if round == 1 && trigger == "player_command" && allow_chat {
                match rx.recv_timeout(Duration::from_millis(85)) {
                    Ok(first_ev) => match first_ev {
                        StreamPlanEvent::EarlyReply(rt) => {
                            if !rt.is_empty()
                                && self.is_goal_still_live(&arc_s, my_gen)
                                && last_delivered_chat.as_deref() != Some(rt.as_str())
                            {
                                if let Some(h) = self.spawn_deliver_chat(
                                    &endpoint,
                                    &g2a_sid,
                                    "player_only",
                                    &rt,
                                ) {
                                    chat_handles.push(h);
                                    early_chat_sent_this_round = true;
                                    last_delivered_chat = Some(rt.clone());
                                }
                                last_reply_text = Some(rt);
                            }
                        }
                        StreamPlanEvent::Step(st) => {
                            pending_raw_steps.push_back(st);
                        }
                        StreamPlanEvent::Done(done_res) => {
                            stream_done = Some(done_res);
                        }
                    },
                    Err(RecvTimeoutError::Timeout) => {
                        let reflex = "⚡ 收到！马上行动～";
                        if self.is_goal_still_live(&arc_s, my_gen) {
                            if let Some(h) = self.spawn_deliver_chat(
                                &endpoint,
                                &g2a_sid,
                                "player_only",
                                reflex,
                            ) {
                                chat_handles.push(h);
                                last_delivered_chat = Some(reflex.to_string());
                            }
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => {
                        stream_done = Some(Err("ai_stream_worker_disconnected".to_string()));
                    }
                }
            }

            // === LIVE TOKEN-STREAM MICRO-QUEUE EXECUTION LOOP (边流式生成、边即时走步) ===
            loop {
                if !self.is_goal_still_live(&arc_s, my_gen) {
                    final_goal_status = "superseded".to_string();
                    round_interrupted_terminal = true;
                    break;
                }

                // 1. Non-blocking drain of all already-buffered events in channel
                while stream_done.is_none() {
                    match rx.try_recv() {
                        Ok(StreamPlanEvent::EarlyReply(rt)) => {
                            if allow_chat
                                && !early_chat_sent_this_round
                                && !rt.is_empty()
                                && last_delivered_chat.as_deref() != Some(rt.as_str())
                            {
                                if let Some(h) = self.spawn_deliver_chat(
                                    &endpoint,
                                    &g2a_sid,
                                    "player_only",
                                    &rt,
                                ) {
                                    chat_handles.push(h);
                                    early_chat_sent_this_round = true;
                                    last_delivered_chat = Some(rt.clone());
                                }
                            }
                            if !rt.is_empty() {
                                last_reply_text = Some(rt);
                            }
                        }
                        Ok(StreamPlanEvent::Step(st)) => {
                            pending_raw_steps.push_back(st);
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
                    match rx.recv() {
                        Ok(StreamPlanEvent::EarlyReply(rt)) => {
                            if allow_chat
                                && !early_chat_sent_this_round
                                && !rt.is_empty()
                                && last_delivered_chat.as_deref() != Some(rt.as_str())
                            {
                                if let Some(h) = self.spawn_deliver_chat(
                                    &endpoint,
                                    &g2a_sid,
                                    "player_only",
                                    &rt,
                                ) {
                                    chat_handles.push(h);
                                    early_chat_sent_this_round = true;
                                    last_delivered_chat = Some(rt.clone());
                                }
                            }
                            if !rt.is_empty() {
                                last_reply_text = Some(rt);
                            }
                            continue;
                        }
                        Ok(StreamPlanEvent::Step(st)) => {
                            pending_raw_steps.push_back(st);
                        }
                        Ok(StreamPlanEvent::Done(done_res)) => {
                            stream_done = Some(done_res);
                        }
                        Err(_) => {
                            stream_done = Some(Err("ai_stream_worker_disconnected".to_string()));
                        }
                    }
                }

                // 2b. Zero-Wait Step-0 + Adaptive Jitter Cushion on Subsequent Chunks:
                // - On Step 0 (`dispatched_steps_this_round == 0`), only micro-peek 12ms so first movement starts IMMEDIATELY!
                // - On Queue 2+ (`dispatched_steps_this_round > 0`), coalesce up to 130ms so movement glides without gaps!
                let cushion_window_ms = if dispatched_steps_this_round == 0 {
                    12
                } else {
                    130
                };
                if !pending_raw_steps.is_empty()
                    && pending_raw_steps.len() < 4
                    && stream_done.is_none()
                {
                    let cushion_deadline =
                        Instant::now() + Duration::from_millis(cushion_window_ms);
                    while pending_raw_steps.len() < 4 && stream_done.is_none() {
                        let now = Instant::now();
                        if now >= cushion_deadline {
                            break;
                        }
                        match rx.recv_timeout(cushion_deadline - now) {
                            Ok(StreamPlanEvent::EarlyReply(rt)) => {
                                if allow_chat
                                    && !early_chat_sent_this_round
                                    && !rt.is_empty()
                                    && last_delivered_chat.as_deref() != Some(rt.as_str())
                                {
                                    if let Some(h) = self.spawn_deliver_chat(
                                        &endpoint,
                                        &g2a_sid,
                                        "player_only",
                                        &rt,
                                    ) {
                                        chat_handles.push(h);
                                        early_chat_sent_this_round = true;
                                        last_delivered_chat = Some(rt.clone());
                                    }
                                }
                                if !rt.is_empty() {
                                    last_reply_text = Some(rt);
                                }
                            }
                            Ok(StreamPlanEvent::Step(st_more)) => {
                                pending_raw_steps.push_back(st_more);
                            }
                            Ok(StreamPlanEvent::Done(done_res)) => {
                                stream_done = Some(done_res);
                                break;
                            }
                            Err(_) => break,
                        }
                    }
                }

                // 3. Dispatch ready streamed steps IMMEDIATELY while remaining tokens continue streaming!
                if !pending_raw_steps.is_empty() && remaining_actions > 0 {
                    let micro_cap = if dispatched_steps_this_round == 0 { 4 } else { 10 }
                        .min(remaining_actions);
                    let mut raw_chunk = Vec::with_capacity(micro_cap);
                    while raw_chunk.len() < micro_cap {
                        let Some(st) = pending_raw_steps.pop_front() else {
                            break;
                        };
                        raw_chunk.push(st);
                    }

                    let validated_chunk = match sanitize_and_validate_steps(
                        &Value::Array(raw_chunk),
                        &capabilities,
                        &frozen_scope,
                        &cur_context,
                        micro_cap,
                    ) {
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
                                "步骤在当前盘面校验未通过（{val_err}），请核对 TRUSTED_ACTIVE_GRANTS 与 params_schema 重新规划！"
                            ));
                            round_interrupted_replan = true;
                            break;
                        }
                    };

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
                            "该微批的首步在完全相同的 state_brief 下已受阻失败，系统已拦截重复尝试；请换一条绕行路线并在 reply_text 里自然地跟玩家说一声！".to_string(),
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
                    {
                        if let Some(Ok(ref fin_p)) = stream_done {
                            if fin_p.goal_status == "continue" {
                                let la_recalled = self.store.recall_recent(&namespace, 4);
                                let la_live_ai = self.current_ai_config();
                                let la_outcomes: Vec<Value> = goal_outcomes
                                    .iter()
                                    .rev()
                                    .take(6)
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
                                    max_plan_steps: MAX_PLAN_STEPS_PER_ROUND,
                                    remaining_actions: remaining_actions
                                        .saturating_sub(chunk_queue_steps.len()),
                                    tempo: ThinkingTempo::FastIntuition,
                                    consecutive_stalls: 0,
                                    plan_summary: fin_p.plan_summary.clone(),
                                    runtime_feedback: Some(
                                        "边做边想流水线无缝续接：前一批尾步正在游戏画面中实时执行（见 in_flight_executing_steps），请基于其完成后的预期盘面直接流式输出下一批步骤！".to_string(),
                                    ),
                                    in_flight_steps: chunk_queue_steps.clone(),
                                };
                                let (la_rx, _) = spawn_live_plan_stream(
                                    Arc::clone(&self.store),
                                    tenant_id.clone(),
                                    Arc::clone(&shared_usage),
                                    planner_mode.clone(),
                                    la_live_ai,
                                    ai_override.clone(),
                                    capabilities.clone(),
                                    frozen_scope.clone(),
                                    cur_context.clone(),
                                    la_view,
                                    objective.clone(),
                                    la_recalled,
                                    la_outcomes,
                                    false,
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
                    last_queue_id = Some(qid.clone());

                    match endpoint.call_core("queue.submit", Some(&g2a_sid), queue_payload.clone())
                    {
                        Ok(receipt) => {
                            let qstate = receipt["queue_state"]
                                .as_str()
                                .unwrap_or("submitted")
                                .to_string();
                            let pre_brief = cur_context["state_brief"].clone();
                            if let Some(latest_ctx) =
                                receipt.get("latest_context").filter(|v| v.is_object())
                            {
                                cur_context = latest_ctx.clone();
                            }

                            let mut chunk_outcomes = Vec::new();
                            let mut had_step_failure = false;
                            let mut had_soft_bump = false;
                            if let Some(sr_arr) = receipt["step_receipts"].as_array() {
                                for sr in sr_arr {
                                    let sidx = sr["step_index"].as_u64().unwrap_or(0) as usize;
                                    let step_args = validated_chunk
                                        .get(sidx)
                                        .map(|st| st.args.clone())
                                        .unwrap_or_else(|| json!({}));
                                    let eff = &sr["effect_summary"];
                                    let soft_blocked = eff["moved"] == json!(false)
                                        || eff["bumped"] == json!(true)
                                        || eff["error"].is_string();
                                    if soft_blocked {
                                        had_soft_bump = true;
                                    }
                                    if sr["state"].as_str() == Some("failed")
                                        || (sidx == 0 && soft_blocked)
                                    {
                                        if sr["state"].as_str() == Some("failed") {
                                            had_step_failure = true;
                                        }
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
                                    chunk_outcomes.push(enriched);
                                    all_step_receipts.push(sr.clone());
                                }
                            }

                            let brief_progressed = cur_context["state_brief"] != pre_brief;
                            if !brief_progressed && !validated_chunk.is_empty() {
                                failed_fingerprints.insert(chunk_step0_fp);
                            }

                            goal_outcomes.extend(chunk_outcomes.iter().cloned());
                            all_submitted_steps.extend(chunk_queue_steps.iter().cloned());
                            remaining_actions =
                                remaining_actions.saturating_sub(chunk_queue_steps.len());
                            dispatched_steps_this_round += chunk_queue_steps.len();
                            last_queue_state = Some(qstate.clone());
                            last_round_base_rev = cur_context["rev"].as_u64().unwrap_or(0);
                            self.update_session_progress(&arc_s, &cur_context, None, &chunk_outcomes);

                            if remaining_actions == 0 {
                                final_goal_status = "continue".to_string();
                                round_interrupted_terminal = true;
                                break;
                            }

                            if had_step_failure
                                || had_soft_bump
                                || qstate == "failed"
                                || !brief_progressed
                            {
                                // Mid-stream real-time brake! Drop remaining buffered steps and replan immediately!
                                consecutive_stalls += 1;
                                prestarted_stream_rx = None;
                                next_tempo = ThinkingTempo::DeepReflect;
                                runtime_feedback = Some(
                                    "刚才边走边试探的动作遇到了阻碍或未改变盘面（请查看 recent_step_outcomes 与当前最新 state_brief），后续预排步已即时刹停！请在 reply_text 里像真人陪玩一样轻松互动一句，立即换条绕行路线！".to_string(),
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

                            consecutive_stalls = 0;
                        }
                        Err(err_obj) => {
                            prestarted_stream_rx = None;
                            if err_obj["code"].as_str() == Some("stale_context")
                                && err_obj["fresh_context"].is_object()
                            {
                                cur_context = err_obj["fresh_context"].clone();
                                last_round_base_rev = cur_context["rev"].as_u64().unwrap_or(0);
                                next_tempo = ThinkingTempo::FastIntuition;
                                runtime_feedback = Some(
                                    "盘面刚刚发生了实时动态更新，请基于最新 state_brief 无缝衔接继续执行！".to_string(),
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
                            self.update_session_progress(&arc_s, &cur_context, pending_confirm, &[]);
                            round_interrupted_terminal = true;
                            break;
                        }
                    }
                }

                if pending_raw_steps.is_empty() && stream_done.is_some() {
                    break;
                }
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
                            "前序流式动作已执行，请基于当前最新 state_brief 继续剩余步骤。".to_string(),
                        );
                        continue;
                    }
                    if allow_chat {
                        let short_e: String = err.chars().take(160).collect();
                        let msg = format!("⚠️ 后置 AI 推理请求失败：{short_e}");
                        let _ = self.deliver_chat(&endpoint, &g2a_sid, "player_only", &msg);
                    }
                    self.clear_goal_if_current(&arc_s, my_gen);
                    return Err(err);
                }
            };

            if let Some(note) = &plan.memory_note {
                let _ = self.store.append_memory(
                    &namespace,
                    &tenant_id,
                    &player_id,
                    &slot_id,
                    "episodic",
                    note,
                );
            }

            plan_summary = plan.plan_summary.clone();
            last_intent_summary = plan.intent_summary.clone();
            if plan.reply_text.is_some() {
                last_reply_text = plan.reply_text.clone();
            }

            if allow_chat && !early_chat_sent_this_round {
                if let Some(txt) = plan.reply_text.as_deref() {
                    if last_delivered_chat.as_deref() != Some(txt) {
                        if let Some(h) =
                            self.spawn_deliver_chat(&endpoint, &g2a_sid, &plan.audience, txt)
                        {
                            chat_handles.push(h);
                            last_delivered_chat = Some(txt.to_string());
                        }
                    }
                }
            }

            if dispatched_steps_this_round == 0 {
                self.update_session_progress(&arc_s, &cur_context, None, &[]);
                if plan.goal_status == "completed" {
                    final_goal_status = "completed".to_string();
                    break;
                }
                if plan.goal_status == "blocked" {
                    final_goal_status = "blocked".to_string();
                    break;
                }
                if round_tempo == ThinkingTempo::OpeningImpulse {
                    // Intentional Gear-1 -> Gear-2 instant handoff when step 0 needs tactical lookahead!
                    next_tempo = ThinkingTempo::FastIntuition;
                    runtime_feedback = None;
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
                next_tempo = ThinkingTempo::VerifyOnly;
                runtime_feedback = Some(
                    "上一批流式动作已全部落地。请极速核验当前 state_brief 是否已 100% 达成 active_goal.objective：若已达成请返回 reply_text=null, steps=[], goal_status='completed'；若仍有未完成部分请立即流式输出剩余步骤！".to_string(),
                );
            } else {
                next_tempo = ThinkingTempo::FastIntuition;
                runtime_feedback = Some(
                    "上一批流式动作顺利推进！请继续基于当前最新 state_brief 流式输出下一批动作直至目标达成。".to_string(),
                );
            }
        }

        for h in chat_handles {
            if h.join().unwrap_or(false) {
                any_chat_delivered = true;
            }
        }

        let aggregate_usage = shared_usage
            .lock()
            .map(|u| u.clone())
            .unwrap_or_default();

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
            "chat_delivered": any_chat_delivered,
            "usage": aggregate_usage.to_json(),
        }))
    }

    fn is_goal_still_live(&self, arc_s: &Arc<Mutex<ProviderSession>>, expected_gen: u64) -> bool {
        arc_s
            .lock()
            .map(|s| s.state == "active" && s.goal_generation == expected_gen)
            .unwrap_or(false)
    }

    fn clear_goal_if_current(&self, arc_s: &Arc<Mutex<ProviderSession>>, expected_gen: u64) {
        if let Ok(mut s) = arc_s.lock() {
            if s.goal_generation == expected_gen {
                s.active_goal_objective = None;
                s.active_goal_round = 0;
            }
        }
    }

    fn spawn_deliver_chat(
        &self,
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
        Some(std::thread::spawn(move || {
            ep.call_core("chat.send", Some(&sid), chat_payload).is_ok()
        }))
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

    fn update_session_progress(
        &self,
        arc_s: &Arc<Mutex<ProviderSession>>,
        latest_ctx: &Value,
        pending_confirm: Option<Value>,
        new_outcomes: &[Value],
    ) {
        if let Ok(mut s) = arc_s.lock() {
            s.updated_ms = now_ms();
            s.latest_context = Some(latest_ctx.clone());
            if let Some(pc) = pending_confirm {
                s.pending_confirmation_queue = Some(pc);
            }
            for item in new_outcomes {
                s.recent_outcomes.push_back(item.clone());
                while s.recent_outcomes.len() > 24 {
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

    pub fn handle_hub_event(self: &Arc<Self>, _hub_id: &str, ev: Value) {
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

        let event_name = ev["event"].as_str().unwrap_or("");
        match event_name {
            "session.closed" => {
                if let Ok(mut s) = arc_s.lock() {
                    s.goal_generation += 1;
                }
                if let Ok(mut map) = self.sessions.write() {
                    map.remove(&provider_session_id);
                }
                if let Ok(mut idx) = self.g2a_index.write() {
                    idx.remove(g2a_sid);
                }
            }
            "queue.declined" => {
                if let Ok(mut s) = arc_s.lock() {
                    let qid = ev["payload"]["queue_id"].as_str();
                    if s.pending_confirmation_queue
                        .as_ref()
                        .and_then(|q| q["queue_id"].as_str())
                        == qid
                    {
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
                        .is_some_and(|d| ev["payload"]["queue_digest"].as_str() == Some(d.as_str()));
                    if !ok_digest {
                        return;
                    }
                    s.pending_confirmation_queue = None;
                    Some((s.endpoint.clone(), s.g2a_session_id.clone(), q))
                };
                if let Some((endpoint, sid, q)) = pending {
                    if let Ok(receipt) = endpoint.call_core("queue.submit", Some(&sid), q) {
                        if let Ok(mut s) = arc_s.lock() {
                            if let Some(latest) =
                                receipt.get("latest_context").filter(|v| v.is_object())
                            {
                                s.latest_context = Some(latest.clone());
                            }
                        }
                    }
                }
            }
            "context.push" => {
                let ctx = ev["payload"].clone();
                if !ctx.is_object() {
                    return;
                }
                let mut prewarm_trigger = None;
                let should_invoke = {
                    let Ok(mut s) = arc_s.lock() else {
                        return;
                    };
                    let prev_ep = s
                        .latest_context
                        .as_ref()
                        .and_then(|c| c["epoch"].as_u64())
                        .unwrap_or(0);
                    let new_ep = ctx["epoch"].as_u64().unwrap_or(0);
                    let is_new_epoch = prev_ep == 0 || (new_ep != 0 && new_ep != prev_ep);
                    if prev_ep != 0 && new_ep != 0 && new_ep != prev_ep {
                        s.goal_generation += 1;
                        s.active_goal_objective = None;
                        s.active_goal_round = 0;
                    }
                    s.latest_context = Some(ctx.clone());
                    s.updated_ms = now_ms();
                    let cmd = ctx["player_command"]
                        .as_str()
                        .map(str::trim)
                        .unwrap_or("")
                        .to_string();
                    if cmd.is_empty()
                        && is_new_epoch
                        && s.state == "active"
                        && s.auto_submit
                        && self.config.ai.is_none()
                    {
                        prewarm_trigger = Some((
                            s.planner_mode.clone(),
                            s.ai_override.clone(),
                            s.capabilities.clone(),
                            s.frozen_scope.clone(),
                            s.namespace.clone(),
                            ctx.clone(),
                        ));
                    }
                    if s.state != "active" || !s.auto_react_events || cmd.is_empty() {
                        false
                    } else {
                        let rev = ctx["rev"].as_u64().unwrap_or(0);
                        let key = (new_ep, rev, cmd);
                        if s.last_reacted_key.as_ref() == Some(&key) {
                            false
                        } else {
                            s.last_reacted_key = Some(key);
                            true
                        }
                    }
                };
                if let Some((pm, aio, caps, scope, ns, p_ctx)) = prewarm_trigger {
                    self.maybe_spawn_board_prewarm(pm, aio, caps, scope, ns, p_ctx, 0);
                }
                if should_invoke {
                    let svc = Arc::clone(self);
                    let psid_owned = provider_session_id.clone();
                    std::thread::spawn(move || {
                        let _ = svc.invoke_session(
                            &psid_owned,
                            json!({
                                "context": ctx,
                                "trigger": "player_command",
                            }),
                        );
                    });
                }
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

    /// Situational Pre-Cognition ("驻场边看边想"):
    /// Quietly pre-computes the continuous opening stream once when a new board/epoch appears,
    /// so holistic player objectives execute in <30ms (or attach mid-flight with zero wasted wait!).
    #[allow(clippy::too_many_arguments)]
    fn maybe_spawn_board_prewarm(
        &self,
        planner_mode: String,
        ai_override: Option<AiEndpointConfig>,
        capabilities: Vec<Value>,
        frozen_scope: Value,
        namespace: String,
        ctx: Value,
        delay_ms: u64,
    ) {
        let live_ai = self.current_ai_config();
        if ai_override.is_none() && live_ai.is_none() {
            return;
        }
        let Some(sig) = structural_state_signature(&frozen_scope, &ctx) else {
            return;
        };

        // Skip if already cached or in-flight for this exact structural board state
        if let Ok(guard) = self.prewarm_cache.lock() {
            if let Some(existing) = guard.1.get(&sig) {
                let is_failed = existing.inner.lock().ok().is_some_and(|st| st.failed);
                if !is_failed {
                    return;
                }
            }
        }

        if self
            .prewarm_busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }

        let shared_stream = Arc::new(SharedPrewarmStream {
            inner: Mutex::new(PrewarmInner {
                events: Vec::new(),
                finished: false,
                failed: false,
                usage_billed: false,
            }),
            cv: Condvar::new(),
        });

        if let Ok(mut guard) = self.prewarm_cache.lock() {
            if !guard.1.contains_key(&sig) {
                guard.0.push_back(sig.clone());
                while guard.0.len() > MAX_PREWARM_CACHE_ENTRIES {
                    if let Some(evicted) = guard.0.pop_front() {
                        guard.1.remove(&evicted);
                    }
                }
            }
            guard.1.insert(sig.clone(), Arc::clone(&shared_stream));
        }

        let store = Arc::clone(&self.store);
        let cache_arc = Arc::clone(&self.prewarm_cache);
        let busy_arc = Arc::clone(&self.prewarm_busy);

        std::thread::spawn(move || {
            if delay_ms > 0 {
                std::thread::sleep(Duration::from_millis(delay_ms));
            }
            let recalled = store.recall_recent(&namespace, 4);
            let objective = "Complete all primary objectives on the current state_brief";
            let goal_view = ActiveGoalPromptView {
                goal_id: "prewarm".to_string(),
                objective: objective.to_string(),
                round: 1,
                max_rounds: MAX_GOAL_ROUNDS,
                max_plan_steps: MAX_PLAN_STEPS_PER_ROUND,
                remaining_actions: MAX_GOAL_TOTAL_ACTIONS,
                tempo: ThinkingTempo::FastIntuition,
                consecutive_stalls: 0,
                plan_summary: String::new(),
                runtime_feedback: None,
                in_flight_steps: Vec::new(),
            };

            let s_reply = Arc::clone(&shared_stream);
            let s_step = Arc::clone(&shared_stream);
            let res = plan_turn_live(
                &planner_mode,
                live_ai.as_ref(),
                ai_override.as_ref(),
                &capabilities,
                &frozen_scope,
                &ctx,
                Some(&goal_view),
                Some(objective),
                &recalled,
                &[],
                move |early_txt| {
                    if let Ok(mut st) = s_reply.inner.lock() {
                        st.events
                            .push(StreamPlanEvent::EarlyReply(early_txt.to_string()));
                    }
                    s_reply.cv.notify_all();
                },
                move |step_val| {
                    if let Ok(mut st) = s_step.inner.lock() {
                        st.events.push(StreamPlanEvent::Step(step_val.clone()));
                    }
                    s_step.cv.notify_all();
                },
            );

            let is_err = res.is_err();
            let steps_cnt = res.as_ref().map(|p| p.steps.len()).unwrap_or(0);
            if let Ok(mut st) = shared_stream.inner.lock() {
                st.failed = is_err;
                st.finished = true;
                st.events.push(StreamPlanEvent::Done(res));
            }
            shared_stream.cv.notify_all();

            if is_err {
                if let Ok(mut guard) = cache_arc.lock() {
                    guard.1.remove(&sig);
                }
            } else {
                eprintln!(
                    "[mot-providerd] prewarm_ready sig={} steps={}",
                    &sig[..sig.len().min(20)],
                    steps_cnt
                );
            }
            busy_arc.store(false, Ordering::Release);
        });
    }

    fn try_attach_board_prewarm(
        &self,
        frozen_scope: &Value,
        cur_context: &Value,
        tenant_id: &str,
        shared_usage: &Arc<Mutex<UsageMetrics>>,
    ) -> Option<Receiver<StreamPlanEvent>> {
        let sig = structural_state_signature(frozen_scope, cur_context)?;
        let shared_pw = {
            let guard = self.prewarm_cache.lock().ok()?;
            let found = guard.1.get(&sig)?.clone();
            if found.inner.lock().ok()?.failed {
                return None;
            }
            found
        };

        eprintln!(
            "[mot-providerd] prewarm_hit sig={} (sub-30ms instant start!)",
            &sig[..sig.len().min(20)]
        );

        let (tx, rx) = channel();
        let store = Arc::clone(&self.store);
        let tid = tenant_id.to_string();
        let usage_arc = Arc::clone(shared_usage);

        std::thread::spawn(move || {
            let mut cursor = 0usize;
            loop {
                let (batch, is_done, bill_plan) = {
                    let Ok(mut st) = shared_pw.inner.lock() else {
                        break;
                    };
                    while cursor >= st.events.len() && !st.finished {
                        st = match shared_pw.cv.wait(st) {
                            Ok(g) => g,
                            Err(_) => return,
                        };
                    }
                    let new_evs: Vec<StreamPlanEvent> = st.events[cursor..].to_vec();
                    cursor = st.events.len();
                    let done_now = st.finished && cursor >= st.events.len();
                    let mut to_bill: Option<UsageMetrics> = None;
                    if done_now && !st.usage_billed {
                        to_bill = st.events.iter().find_map(|ev| match ev {
                            StreamPlanEvent::Done(Ok(ref p)) => Some(p.usage.clone()),
                            _ => None,
                        });
                        if to_bill.is_some() {
                            st.usage_billed = true;
                        }
                    }
                    (new_evs, done_now, to_bill)
                };

                if let Some(ref u_metrics) = bill_plan {
                    store.record_usage(&tid, u_metrics);
                    if let Ok(mut u) = usage_arc.lock() {
                        u.prompt_tokens += u_metrics.prompt_tokens;
                        u.completion_tokens += u_metrics.completion_tokens;
                        u.total_tokens += u_metrics.total_tokens;
                        u.billable_calls += u_metrics.billable_calls;
                        u.model = u_metrics.model.clone();
                        u.planner = u_metrics.planner.clone();
                    }
                }

                for ev in batch {
                    if tx.send(ev).is_err() {
                        return;
                    }
                }
                if is_done {
                    break;
                }
            }
        });

        Some(rx)
    }
}

fn structural_state_signature(frozen_scope: &Value, ctx: &Value) -> Option<String> {
    let has_ready = ctx["active_methods"]
        .as_array()
        .is_some_and(|arr| arr.iter().any(|g| g["readiness"].as_str() == Some("ready")));
    if !has_ready {
        return None;
    }
    let brief_obj = ctx["state_brief"].as_object()?;
    if brief_obj.is_empty() || brief_obj.get("won") == Some(&json!(true)) {
        return None;
    }
    let mut clean_brief = brief_obj.clone();
    clean_brief.remove("last_feedback");
    clean_brief.remove("ui_status");
    clean_brief.remove("timestamp_ms");

    let composite = json!({
        "permitted": frozen_scope["permitted_methods"],
        "active": ctx["active_methods"],
        "brief": Value::Object(clean_brief),
    });
    let raw = composite.to_string();
    jcs::parse_strict_json(&raw)
        .ok()
        .and_then(|v| jcs::digest_sha256("g2a.prewarm.v1", &v).ok())
        .or(Some(raw))
}

fn is_holistic_completion_command(cmd: &str) -> bool {
    let s = cmd.trim().to_ascii_lowercase();
    if s.is_empty() {
        return false;
    }
    let directional_or_partial = [
        "左上", "左下", "右上", "右下", "左边", "右边", "左侧", "右侧", "上面", "下面", "上方",
        "下方", "往上", "往下", "往左", "往右", "向上", "向下", "向左", "向右", "一格", "一步",
        "两步", "第一个", " top", " bottom", " left", " right", " up", " down", " one ",
    ];
    if directional_or_partial.iter().any(|kw| s.contains(kw)) {
        return false;
    }
    let holistic = [
        "所有",
        "全部",
        "通关",
        "过关",
        "完成",
        "解决",
        "搞定",
        "目标位置",
        "自动",
        "all",
        "complete",
        "solve",
        "clear",
        "finish",
        "win",
    ];
    holistic.iter().any(|kw| s.contains(kw))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holistic_command_filter_distinguishes_full_objectives_from_directional_commands() {
        assert!(is_holistic_completion_command("将所有目标物移动到目标位置"));
        assert!(is_holistic_completion_command("帮我过关"));
        assert!(!is_holistic_completion_command("把左上角的目标往下移动"));
        assert!(!is_holistic_completion_command("往上移动一步"));
    }

    #[test]
    fn structural_signature_ignores_transient_last_feedback_echo() {
        let scope = json!({"permitted_methods": {"#20": ["player"]}});
        let c1 = json!({
            "active_methods": [{"method_id": "#20", "actor": "player", "readiness": "ready"}],
            "state_brief": {"level": 1, "player_pos": [4, 4], "last_feedback": "loaded"}
        });
        let c2 = json!({
            "active_methods": [{"method_id": "#20", "actor": "player", "readiness": "ready"}],
            "state_brief": {"level": 1, "player_pos": [4, 4], "last_feedback": "waiting for plan..."}
        });
        let c3 = json!({
            "active_methods": [{"method_id": "#20", "actor": "player", "readiness": "ready"}],
            "state_brief": {"level": 1, "player_pos": [3, 4], "last_feedback": "moved"}
        });
        assert_eq!(
            structural_state_signature(&scope, &c1),
            structural_state_signature(&scope, &c2)
        );
        assert_ne!(
            structural_state_signature(&scope, &c1),
            structural_state_signature(&scope, &c3)
        );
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
    let sdk_f =
        jcs::parse_strict_json(&f.to_string()).map_err(|_| "invalid_frozen_scope_json")?;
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

#[allow(clippy::too_many_arguments)]
fn spawn_live_plan_stream(
    store: Arc<ProviderStore>,
    tenant_id: String,
    shared_usage: Arc<Mutex<UsageMetrics>>,
    planner_mode: String,
    live_ai: Option<AiEndpointConfig>,
    override_ai: Option<AiEndpointConfig>,
    capabilities: Vec<Value>,
    frozen_scope: Value,
    context: Value,
    goal_view: ActiveGoalPromptView,
    objective: String,
    recalled: Vec<String>,
    recent_tail: Vec<Value>,
    auto_prelaunch_gear2: bool,
) -> (Receiver<StreamPlanEvent>, PrelaunchedStreamSlot) {
    let (tx, rx) = channel();
    let gear2_slot: PrelaunchedStreamSlot = Arc::new(Mutex::new(None));
    let gear2_slot_worker = Arc::clone(&gear2_slot);

    std::thread::spawn(move || {
        let tx_reply = tx.clone();
        let tx_step = tx.clone();
        let res = plan_turn_live(
            &planner_mode,
            live_ai.as_ref(),
            override_ai.as_ref(),
            &capabilities,
            &frozen_scope,
            &context,
            Some(&goal_view),
            Some(objective.as_str()),
            &recalled,
            &recent_tail,
            move |early_txt| {
                let _ = tx_reply.send(StreamPlanEvent::EarlyReply(early_txt.to_string()));
            },
            move |step_val| {
                let _ = tx_step.send(StreamPlanEvent::Step(step_val.clone()));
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

            // Dual-Gear Instant Overlap:
            // The millisecond Gear 1 (`OpeningImpulse`) finishes streaming with `goal_status == "continue"`,
            // immediately launch Gear 2 (`FastIntuition`, 32 steps) WITHOUT waiting for `queue.submit` animation
            // (skipping speculative pre-launch only when a step mutates a discrete `target_id` grant list).
            let mutates_discrete_target = p
                .steps
                .iter()
                .any(|st| st.args.get("target_id").is_some());
            if auto_prelaunch_gear2
                && p.goal_status == "continue"
                && (p.steps.is_empty() || (p.steps.len() >= 2 && !mutates_discrete_target))
            {
                let in_flight_qsteps: Vec<Value> = p
                    .steps
                    .iter()
                    .enumerate()
                    .map(|(i, st)| st.to_queue_step(i))
                    .collect();
                let g2_view = ActiveGoalPromptView {
                    goal_id: goal_view.goal_id.clone(),
                    objective: objective.clone(),
                    round: goal_view.round + 1,
                    max_rounds: goal_view.max_rounds,
                    max_plan_steps: goal_view.max_plan_steps,
                    remaining_actions: goal_view
                        .remaining_actions
                        .saturating_sub(in_flight_qsteps.len()),
                    tempo: ThinkingTempo::FastIntuition,
                    consecutive_stalls: 0,
                    plan_summary: p.plan_summary.clone(),
                    runtime_feedback: if in_flight_qsteps.is_empty() {
                        None
                    } else {
                        Some(
                            "第1档起手接近步正在画面中实时移动（见 in_flight_executing_steps），请基于其到位后的预期盘面直接连贯流式输出后续完整步骤！".to_string(),
                        )
                    },
                    in_flight_steps: in_flight_qsteps,
                };
                let (g2_rx, _) = spawn_live_plan_stream(
                    store,
                    tenant_id,
                    shared_usage,
                    planner_mode,
                    live_ai,
                    override_ai,
                    capabilities,
                    frozen_scope,
                    context,
                    g2_view,
                    objective,
                    recalled,
                    recent_tail,
                    false,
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
