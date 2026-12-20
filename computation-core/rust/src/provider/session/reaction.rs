use super::*;

pub(super) const EXTENSION: &str = "org.mot.companion.reaction.v1";
const COOLDOWN_MS: u64 = 2_000;
const FAILURE_COOLDOWN_MS: u64 = 10_000;
// Cover the Hub SSE history window, without retaining unbounded command history.
const RECENT_EVENT_LIMIT: usize = 64;
pub(super) const OBJECTIVE: &str = "Respond only to the current meaningful change as a cooperative companion. \
    Prefer a brief useful observation or a small, clearly justified companion action. \
    There is no new player command: do not take over the player, invent a goal, or resume a stopped task. \
    Use the partial reaction_observation in runtime_feedback to understand what changed, not to infer causes. \
    The latest state is authoritative; missing baseline or omitted fields are unknown, not proof of no change. \
    If no useful help is justified, return steps=[], reply_text=null, goal_status=completed.";

#[derive(Default)]
pub(super) struct ReactionState {
    pub(super) enabled: bool,
    paused: bool,
    recent_command_events: std::collections::VecDeque<String>,
    recent_stop_events: std::collections::VecDeque<String>,
    last_seen: Option<(u64, u64)>,
    last_started_ms: Option<u64>,
    failure_backoff_until_ms: Option<u64>,
    ticket: u64,
    pending: Option<(u64, u64)>,
    baseline: Option<super::reaction_evidence::ReactionBaseline>,
}

impl ReactionState {
    pub(super) fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn new(enabled: bool) -> Self {
        Self {
            enabled,
            ..Self::default()
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.ticket = self.ticket.wrapping_add(1);
        self.pending = None;
        self.baseline = None;
    }

    pub(super) fn pause(&mut self) {
        self.invalidate();
        self.paused = true;
    }

    pub(super) fn resume(&mut self) {
        self.invalidate();
        self.paused = false;
        self.failure_backoff_until_ms = None;
    }

    pub(super) fn record_failure(&mut self, now: u64) {
        self.failure_backoff_until_ms = Some(now.saturating_add(FAILURE_COOLDOWN_MS));
    }

    pub(super) fn clear_failure_backoff(&mut self) {
        self.failure_backoff_until_ms = None;
    }

    // IDs are stable across replay, but distinct commands may share a game revision.
    fn remember_command_event(&mut self, id: &str) -> bool {
        remember_event(&mut self.recent_command_events, id)
    }

    pub(super) fn remember_stop_event(&mut self, id: &str) -> bool {
        remember_event(&mut self.recent_stop_events, id)
    }

    fn observe(
        &mut self,
        ctx: &Value,
        changed: bool,
        available: bool,
        now: u64,
    ) -> Option<(u64, u64)> {
        let epoch = ctx["epoch"].as_u64()?;
        let rev = ctx["rev"].as_u64()?;
        if epoch == 0
            || rev == 0
            || ctx["extensions_data"][EXTENSION]["significant_rev"].as_u64() != Some(rev)
            || self.last_seen.is_some_and(|seen| (epoch, rev) <= seen)
        {
            return None;
        }
        // Consume busy/stopped events too: replay must not revive an old intention.
        self.last_seen = Some((epoch, rev));
        if !self.enabled || self.paused || !changed || !available || self.pending.is_some() {
            return None;
        }
        self.ticket = self.ticket.wrapping_add(1);
        self.pending = Some((self.ticket, epoch));
        let start_delay = self
            .last_started_ms
            .map(|last| COOLDOWN_MS.saturating_sub(now.saturating_sub(last)))
            .unwrap_or(0);
        let failure_delay = self
            .failure_backoff_until_ms
            .map(|until| until.saturating_sub(now))
            .unwrap_or(0);
        Some((self.ticket, start_delay.max(failure_delay)))
    }
}

fn remember_event(events: &mut std::collections::VecDeque<String>, id: &str) -> bool {
    if events.iter().any(|seen| seen == id) {
        return false;
    }
    if events.len() >= RECENT_EVENT_LIMIT {
        events.pop_front();
    }
    events.push_back(id.to_owned());
    true
}

fn available(s: &ProviderSession) -> bool {
    s.state == "active"
        && s.auto_react_events
        && s.auto_submit
        && s.active_goals_in_flight == 0
        && s.active_goal_round == 0
        && s.active_goal_objective.is_none()
        && s.active_goal_queue_id.is_none()
        && s.confirmation_queue_id.is_none()
        && s.pending_confirmation_queue.is_none()
        && (s.frozen_scope["allow_chat"].as_bool() == Some(true)
            || s.frozen_scope["permitted_methods"]
                .as_object()
                .is_some_and(|methods| {
                    methods.values().any(|actors| {
                        actors
                            .as_array()
                            .is_some_and(|actors| actors.iter().any(|a| a == "companion"))
                    })
                }))
}

fn changed_context(previous: Option<&Value>, ctx: &Value) -> bool {
    previous.is_some_and(|prev| {
        prev["epoch"].as_u64().is_some_and(|ep| ep != 0)
            && prev["epoch"] == ctx["epoch"]
            && ctx["rev"].as_u64() > prev["rev"].as_u64()
            && (prev["state_brief"] != ctx["state_brief"]
                || !super::reaction_grants::same_grants(
                    &prev["active_methods"],
                    &ctx["active_methods"],
                ))
    })
}

pub(super) fn companion_scope(scope: &Value) -> Value {
    let mut scoped = scope.clone();
    let mut methods = Map::new();
    if let Some(permitted) = scope["permitted_methods"].as_object() {
        for (method, actors) in permitted {
            if actors
                .as_array()
                .is_some_and(|a| a.iter().any(|a| a == "companion"))
            {
                methods.insert(method.clone(), json!(["companion"]));
            }
        }
    }
    scoped["permitted_methods"] = Value::Object(methods);
    scoped
}

/// The Hub's revision zero is an uninitialized baseline, not a game snapshot.
/// Reject contradictory zero-revision payloads; a legitimate empty one may
/// still carry a new player's command or fence the previous scene.
pub(super) fn uninitialized_baseline(ctx: &Value) -> bool {
    ctx["rev"].as_u64() == Some(0)
        && ctx["state_brief"]
            .as_object()
            .is_some_and(|brief| brief.is_empty())
        && ctx["active_methods"]
            .as_array()
            .is_some_and(|methods| methods.is_empty())
}

impl ProviderService {
    pub(super) fn handle_context_push(
        self: &Arc<Self>,
        provider_session_id: String,
        arc_s: Arc<Mutex<ProviderSession>>,
        ev: &Value,
    ) {
        let ctx = &ev["payload"];
        if !ctx.is_object()
            || ctx["epoch"].as_u64().is_none_or(|epoch| epoch == 0)
            || ctx["rev"]
                .as_u64()
                .is_none_or(|rev| rev == 0 && !uninitialized_baseline(ctx))
        {
            return;
        }
        let has_ai = self.current_ai_config().is_some();
        let (command_generation, scheduled) = {
            let Ok(mut s) = arc_s.lock() else { return };
            if s.state == "closed" {
                return;
            }
            let prev_ep = s
                .context()
                .and_then(|c| c["epoch"].as_u64())
                .unwrap_or(s.last_known_epoch.max(s.memory_epoch));
            let prev_rev = s
                .context()
                .and_then(|c| c["rev"].as_u64())
                .unwrap_or(s.last_known_rev);
            let new_ep = ctx["epoch"].as_u64().unwrap_or(0);
            let new_rev = ctx["rev"].as_u64().unwrap_or(0);
            if (prev_ep != 0 && new_ep != 0 && new_ep < prev_ep)
                || (prev_ep != 0 && new_ep == prev_ep && new_rev < prev_rev)
            {
                return;
            }
            let cmd = ctx["player_command"].as_str().unwrap_or("").trim();
            let ev_id = ev["event_id"].as_str().unwrap_or("").trim();
            if s.state == "active"
                && s.auto_react_events
                && !cmd.is_empty()
                && !ev_id.is_empty()
                && !s.reaction.remember_command_event(ev_id)
            {
                // Do not replace the current context or interrupt a newer goal on replay.
                return;
            }
            let changed = changed_context(s.context(), ctx)
                // A negotiated significant push can rehydrate an evicted baseline;
                // quiet pushes still cannot wake it or allocate resident context.
                || (s.context_evicted && prev_ep != 0 && new_ep == prev_ep && new_rev > prev_rev);
            let is_new_epoch = prev_ep == 0 || (new_ep != 0 && new_ep > prev_ep);
            if prev_ep != 0 && new_ep > prev_ep {
                interrupt_goal(&mut s);
                s.clear_epoch_memory();
            }
            if is_new_epoch {
                s.reaction.invalidate();
            } else {
                self.capture_passive_observation(&mut s, ctx);
            }
            s.memory_epoch = new_ep.max(s.memory_epoch);
            s.last_known_epoch = new_ep.max(s.last_known_epoch);
            s.last_known_rev = new_rev;
            s.updated_ms = now_ms();
            let can_react = available(&s) && (has_ai || s.ai_override.is_some());
            let scheduled = if cmd.is_empty() {
                let now = s.updated_ms;
                s.reaction.observe(ctx, changed, can_react, now)
            } else {
                None
            };
            if scheduled.is_some() {
                s.reaction.baseline = s
                    .context()
                    .and_then(super::reaction_evidence::ReactionBaseline::capture);
            }
            if !cmd.is_empty() || scheduled.is_some() || s.reaction.pending.is_some() {
                s.last_active_ms = s.updated_ms;
                if s.context_evicted {
                    s.context_evicted = false;
                    self.total_rehydrations.fetch_add(1, Ordering::Relaxed);
                }
                s.set_context(ctx);
            } else if s.context_evicted {
                s.latest_context = None;
            } else {
                s.set_context(ctx);
            }
            let generation = if s.state == "active" && s.auto_react_events && !cmd.is_empty() {
                let key = if ev_id.is_empty() {
                    format!("ctx:{new_ep}:{new_rev}:{cmd}")
                } else {
                    format!("ev:{ev_id}")
                };
                if s.last_reacted_key.as_ref() == Some(&key) {
                    None
                } else {
                    s.last_reacted_key = Some(key);
                    s.reaction.resume();
                    interrupt_goal(&mut s);
                    s.active_goal_objective = Some(cmd.to_owned());
                    s.active_goal_round = 1;
                    Some(s.goal_generation)
                }
            } else {
                None
            };
            (generation, scheduled)
        };
        if let Some(generation) = command_generation {
            let svc = Arc::clone(self);
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = svc.invoke_session_inner(
                    &provider_session_id,
                    json!({"context": ctx, "trigger": "player_command"}),
                    Some(generation),
                    None,
                );
            });
        } else if let Some((ticket, delay)) = scheduled {
            let svc = Arc::clone(self);
            std::thread::spawn(move || {
                if delay > 0 {
                    std::thread::sleep(Duration::from_millis(delay));
                }
                let reserved = {
                    let Ok(mut s) = arc_s.lock() else { return };
                    reserve_reaction(&mut s, ticket, now_ms())
                };
                if let Some((generation, ctx, baseline)) = reserved {
                    match svc.invoke_session_inner(
                        &provider_session_id,
                        json!({"context": ctx, "trigger": "proactive"}),
                        Some(generation),
                        baseline,
                    ) {
                        Ok(_) => {
                            if let Ok(mut s) = arc_s.lock() {
                                s.reaction.clear_failure_backoff();
                            }
                        }
                        Err(error) => {
                            if error.starts_with("stale_goal_") {
                                return;
                            }
                            let Ok(mut s) = arc_s.lock() else { return };
                            if s.state != "active" || s.goal_generation != generation {
                                return;
                            }
                            s.reaction.record_failure(now_ms());
                            // Failed autonomous attempts remain visible in activity, without
                            // exposing endpoint details or pretending an action succeeded.
                            if s.record_goal_activity(
                                &svc.store,
                                generation,
                                "proactive",
                                "proactive_planning_failed",
                                "failed",
                                None,
                                None,
                                None,
                                0,
                                &UsageMetrics::default(),
                            )
                            .is_err()
                            {
                                return;
                            }
                        }
                    }
                }
            });
        }
    }
}

fn reserve_reaction(
    s: &mut ProviderSession,
    ticket: u64,
    now: u64,
) -> Option<(
    u64,
    Value,
    Option<super::reaction_evidence::ReactionBaseline>,
)> {
    if s.reaction.pending != Some((ticket, s.memory_epoch)) {
        return None;
    }
    s.reaction.pending = None;
    let baseline = s.reaction.baseline.take();
    if !s.reaction.enabled || s.reaction.paused || !available(s) {
        return None;
    }
    let ctx = s.context()?;
    if baseline
        .as_ref()
        .is_some_and(|previous| previous.returned_to_surface(ctx))
    {
        return None;
    }
    let ctx = ctx.clone();
    s.reaction.last_started_ms = Some(now);
    interrupt_goal(s);
    s.active_goal_objective = Some(OBJECTIVE.to_owned());
    s.active_goal_round = 1;
    Some((s.goal_generation, ctx, baseline))
}

#[cfg(test)]
#[path = "reaction_gate_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "reaction_dispatch_tests.rs"]
mod dispatch_tests;
