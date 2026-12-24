pub mod http;
pub mod llm;
mod memory_lookup_request;
mod memory_mentions;
mod memory_observation;
mod memory_remote;
pub mod session;
pub mod store;
pub mod transport;

pub use memory_remote::MemorySearchConfig;

use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug)]
pub struct PricingConfig {
    pub base_credits_per_call: i64,
    pub credits_per_1k_tokens: i64,
}

impl Default for PricingConfig {
    fn default() -> Self {
        Self {
            base_credits_per_call: 2,
            credits_per_1k_tokens: 5,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ProviderConfig {
    pub provider_id: String,
    pub provider_name: String,
    pub listen_addr: String,
    pub api_key: String,
    pub relay_token: String,
    pub planner_mode: String, // "auto" | "llm" | "rules"
    pub ai: Option<llm::AiEndpointConfig>,
    pub db_path: String,
    pub pricing: PricingConfig,
    pub heartbeat_interval_sec: u64,
    pub idle_evict_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContextQuerySpec {
    pub slice_keys: Vec<String>,
    pub keywords: Vec<String>,
    pub entry_ids: Vec<String>,
    pub limit_per_slice: usize,
}

impl ContextQuerySpec {
    pub fn to_wire_json(&self) -> Value {
        json!({
            "slice_keys": self.slice_keys,
            "keywords": self.keywords,
            "entry_ids": self.entry_ids,
            "limit_per_slice": if self.limit_per_slice == 0 { 10 } else { self.limit_per_slice.min(32) },
        })
    }

    pub fn dedup_signature(&self) -> String {
        let mut sk = self.slice_keys.clone();
        sk.sort();
        sk.dedup();
        let mut kw = self.keywords.clone();
        kw.sort();
        kw.dedup();
        let mut ids = self.entry_ids.clone();
        ids.sort();
        ids.dedup();
        let limit = if self.limit_per_slice == 0 {
            10
        } else {
            self.limit_per_slice.min(32)
        };
        format!("s={sk:?}|k={kw:?}|id={ids:?}|limit={limit}")
    }
}

#[derive(Clone, Debug, Default)]
pub struct UsageMetrics {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    pub model: String,
    pub planner: String,
    pub billable_calls: u64,
}

impl UsageMetrics {
    pub fn to_json(&self) -> Value {
        json!({
            "prompt_tokens": self.prompt_tokens,
            "completion_tokens": self.completion_tokens,
            "total_tokens": self.total_tokens,
            "model": self.model,
            "planner": self.planner,
            "billable_calls": self.billable_calls,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlannedStep {
    pub method_id: String,
    pub actor: String,
    pub args: Value,
}

impl PlannedStep {
    pub fn to_queue_step(&self, step_index: usize) -> Value {
        json!({
            "step_index": step_index,
            "method_id": self.method_id,
            "actor": self.actor,
            "args": self.args,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpeningHandoff {
    Deliberate,
}

#[derive(Clone, Debug)]
pub struct PlanOutput {
    pub intent_summary: String,
    pub plan_summary: String,
    pub goal_status: String,
    pub reply_text: Option<String>,
    pub audience: String,
    pub memory_note: Option<String>,
    pub steps: Vec<PlannedStep>,
    pub context_queries: Vec<ContextQuerySpec>,
    pub handoff: Option<OpeningHandoff>,
    pub usage: UsageMetrics,
}

#[derive(Clone, Debug)]
pub struct ActivityRecord {
    pub seq: u64,
    pub timestamp_ms: u64,
    pub trigger: String,
    pub intent_summary: String,
    pub goal_status: String,
    pub queue_id: Option<String>,
    pub queue_state: Option<String>,
    pub reply_text: Option<String>,
    pub steps_count: usize,
    pub usage: UsageMetrics,
}

impl ActivityRecord {
    pub fn to_json(&self) -> Value {
        json!({
            "seq": self.seq,
            "timestamp_ms": self.timestamp_ms,
            "trigger": self.trigger,
            "intent_summary": self.intent_summary,
            "goal_status": self.goal_status,
            "queue_id": self.queue_id,
            "queue_state": self.queue_state,
            "reply_text": self.reply_text,
            "steps_count": self.steps_count,
            "usage": self.usage.to_json(),
        })
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
#[cfg(test)]
mod perf;
