use super::{CoreEndpoint, ProviderSession};
use crate::provider::ContextQuerySpec;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub(super) struct QueryBudget {
    pub(super) batches: usize,
    attempted: HashSet<String>,
}

#[derive(Default)]
pub(super) struct QueryResult {
    pub(super) started: bool,
    pub(super) slices: Map<String, Value>,
    failed: usize,
}

impl QueryResult {
    pub(super) fn feedback(&self, acted: bool) -> String {
        if self.failed > 0 {
            return format!(
                "本地冷数据查询有 {} 项失败或返回无效上下文；这不代表未命中或目标不存在。只使用 state_brief、matched_cold_slices 与 queried_cold_slices 中已确认的事实；缺少必要信息时说明限制，不猜测，也不要重复同一查询。",
                self.failed
            );
        }
        if self.slices.is_empty() {
            return "本地冷数据查询成功但未返回额外条目；仅在现有事实足够时行动，否则说明缺少的信息，不将未命中推断为目标不存在。".into();
        }
        if acted {
            "前序动作已结算，本地冷数据已注入 queried_cold_slices；结合实际回执与最新状态判断后续步骤，不把查询成功当作动作成功。".into()
        } else {
            "本地冷数据已注入 queried_cold_slices，请基于已确认的事实决定后续操作或回答玩家。"
                .into()
        }
    }
}

#[derive(Clone)]
pub(super) struct QueryRound {
    pub(super) endpoint: CoreEndpoint,
    pub(super) session_id: String,
    pub(super) slot_id: String,
    pub(super) epoch: u64,
    pub(super) generation: u64,
    pub(super) session: Arc<Mutex<ProviderSession>>,
    pub(super) budget: Arc<Mutex<QueryBudget>>,
    pub(super) total_attempts: Arc<AtomicU64>,
    pub(super) result: Arc<Mutex<Option<QueryResult>>>,
}

impl QueryRound {
    fn is_live(&self) -> bool {
        self.session.lock().is_ok_and(|s| {
            s.state == "active"
                && s.goal_generation == self.generation
                && s.last_known_epoch == self.epoch
                && s.active_goal_objective.is_some()
        })
    }

    pub(super) fn take_or_run(&self, specs: &[ContextQuerySpec]) -> QueryResult {
        let prefetched = self.result.lock().unwrap().take();
        prefetched.unwrap_or_else(|| self.run(specs, || true))
    }

    // Called by the planner worker before it publishes Done; streamed steps can
    // already be executing on the session worker. Never hold a lock across RPC.
    pub(super) fn prefetch(&self, specs: &[ContextQuerySpec], wanted: impl Fn() -> bool) {
        let batch = self.run(specs, &wanted);
        if wanted() && self.is_live() {
            *self.result.lock().unwrap() = Some(batch);
        }
    }

    fn run(&self, specs: &[ContextQuerySpec], wanted: impl Fn() -> bool) -> QueryResult {
        let mut result = QueryResult::default();
        let mut attempts = 0;
        for spec in specs {
            if attempts == 3 || !self.is_live() {
                break;
            }
            {
                let mut budget = self.budget.lock().unwrap();
                if !wanted() || (!result.started && budget.batches >= 4) {
                    break;
                }
                if !budget.attempted.insert(spec.dedup_signature()) {
                    continue;
                }
                if !result.started {
                    budget.batches += 1;
                    result.started = true;
                }
            }
            attempts += 1;
            self.total_attempts.fetch_add(1, Ordering::Relaxed);
            let reply = self.endpoint.call_core(
                "context.query",
                Some(&self.session_id),
                spec.to_wire_json(),
            );
            if !wanted() || !self.is_live() {
                break;
            }
            match reply {
                Ok(reply)
                    if reply["slot_id"].as_str() == Some(&self.slot_id)
                        && reply["epoch"].as_u64() == Some(self.epoch)
                        && reply["slices"].is_object() =>
                {
                    super::merge_context_query_reply(
                        &mut result.slices,
                        &reply,
                        &self.slot_id,
                        self.epoch,
                    );
                }
                _ => result.failed += 1,
            }
        }
        result
    }
}

#[cfg(test)]
#[path = "query_tests.rs"]
mod tests;
