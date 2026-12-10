use super::*;

pub(super) const EXTENSION: &str = "org.mot.companion.reaction.v1";
const COOLDOWN_MS: u64 = 2_000;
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
    last_seen: Option<(u64, u64)>,
    last_started_ms: Option<u64>,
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
        let delay = self
            .last_started_ms
            .map(|last| COOLDOWN_MS.saturating_sub(now.saturating_sub(last)))
            .unwrap_or(0);
        Some((self.ticket, delay))
    }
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
            || ctx["rev"].as_u64().is_none_or(|rev| rev == 0)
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
            let cmd = ctx["player_command"].as_str().unwrap_or("").trim();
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
                let ev_id = ev["event_id"].as_str().unwrap_or("").trim();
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
                    if let Err(error) = svc.invoke_session_inner(
                        &provider_session_id,
                        json!({"context": ctx, "trigger": "proactive"}),
                        Some(generation),
                        baseline,
                    ) {
                        if error.starts_with("stale_goal_")
                            || !arc_s.lock().is_ok_and(|s| {
                                s.state == "active" && s.goal_generation == generation
                            })
                        {
                            return;
                        }
                        // Failed autonomous attempts remain visible in activity, without
                        // exposing endpoint details or pretending an action succeeded.
                        let _ = svc.record_goal_activity(
                            &arc_s,
                            "proactive",
                            "proactive_planning_failed",
                            "failed",
                            None,
                            None,
                            None,
                            0,
                            &UsageMetrics::default(),
                        );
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
    let ctx = s.context()?.clone();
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
