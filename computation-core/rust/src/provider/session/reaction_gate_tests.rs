use super::*;

fn context(rev: u64, phase: u64) -> Value {
    json!({
        "epoch": 2, "rev": rev, "state_brief": {"phase": phase},
        "active_methods": [],
        "extensions_data": {EXTENSION: {"significant_rev": rev}},
    })
}

fn session() -> ProviderSession {
    let mut s = super::super::tests::make_session("fixture", 0, 0);
    s.reaction = ReactionState::new(true);
    s.frozen_scope = json!({"allow_chat": true});
    s.set_context(&context(7, 0));
    s
}

#[test]
fn reaction_requires_negotiated_fresh_significant_change() {
    let previous = context(7, 0);
    let mut ctx = context(8, 1);
    assert!(changed_context(Some(&previous), &ctx));
    assert!(!changed_context(None, &ctx));
    assert!(!changed_context(Some(&ctx), &ctx));
    assert!(!changed_context(Some(&ctx), &context(9, 1)));
    let mut other_epoch = ctx.clone();
    other_epoch["epoch"] = json!(3);
    assert!(!changed_context(Some(&previous), &other_epoch));
    let mut gate = ReactionState::new(true);
    ctx["extensions_data"][EXTENSION]["significant_rev"] = json!(7);
    assert!(gate.observe(&ctx, true, true, 0).is_none());
    ctx["extensions_data"] = json!({});
    assert!(gate.observe(&ctx, true, true, 0).is_none());
    ctx = context(8, 1);
    assert!(ReactionState::default()
        .observe(&ctx, true, true, 0)
        .is_none());
    assert!(gate.observe(&ctx, true, true, 0).is_some());
    assert!(gate.observe(&ctx, true, true, 0).is_none());
    assert!(gate.observe(&context(7, 2), true, true, 0).is_none());
}

#[test]
fn reaction_coalesces_cooldown_without_losing_latest_context() {
    let mut s = session();
    let first = context(8, 1);
    let (ticket, delay) = s.reaction.observe(&first, true, true, 1_000).unwrap();
    assert_eq!(delay, 0);
    s.set_context(&first);
    assert!(reserve_reaction(&mut s, ticket, 1_000).is_some());
    assert!(reserve_reaction(&mut s, ticket, 1_000).is_none());
    // Simulate the original turn finishing; new external events can now assist.
    s.active_goal_round = 0;
    s.active_goal_objective = None;
    let (next, delay) = s
        .reaction
        .observe(&context(9, 2), true, true, 1_500)
        .unwrap();
    assert_eq!(delay, 1_500);
    s.reaction.baseline = super::super::reaction_evidence::ReactionBaseline::capture(&first);
    assert!(s
        .reaction
        .observe(&context(10, 3), true, true, 1_600)
        .is_none());
    s.set_context(&context(10, 3));
    assert!(reserve_reaction(&mut s, ticket, 3_000).is_none());
    let (generation, ctx, baseline) = reserve_reaction(&mut s, next, 3_000).unwrap();
    let feedback: Value =
        serde_json::from_str(&super::super::reaction_evidence::feedback(baseline, &ctx)).unwrap();
    assert_eq!(
        feedback["reaction_observation"]["changes"],
        json!([
            {"path": "/state_brief/phase", "before": 1, "after": 3}
        ])
    );
    assert_eq!(feedback["reaction_observation"]["from_rev"], 8);
    assert_eq!(feedback["reaction_observation"]["to_rev"], 10);
    assert!(s.reaction.baseline.is_none());
    assert_eq!(ctx["rev"], 10);
    assert_eq!(ctx["state_brief"]["phase"], 3);
    assert_eq!(generation, 2);
}

#[test]
fn reaction_never_preempts_work_or_confirmation_and_rechecks_at_dispatch() {
    for mode in 0..8 {
        let mut s = session();
        match mode {
            0 => s.active_goals_in_flight = 1,
            1 => s.active_goal_round = 1,
            2 => s.active_goal_objective = Some("player task".into()),
            3 => s.active_goal_queue_id = Some("queue".into()),
            4 => s.pending_confirmation_queue = Some(json!({"queue_id": "pending"})),
            5 => s.state = "suspended".into(),
            6 => s.auto_react_events = false,
            7 => s.auto_submit = false,
            _ => unreachable!(),
        }
        assert!(!available(&s), "mode {mode}");
        assert!(s.reaction.observe(&context(8, 1), true, false, 0).is_none());
    }
    let mut s = session();
    let (ticket, _) = s.reaction.observe(&context(8, 1), true, true, 0).unwrap();
    s.active_goal_round = 1;
    assert!(reserve_reaction(&mut s, ticket, 2_000).is_none());
}

#[test]
fn reaction_stop_and_epoch_invalidation_cancel_timers_without_auto_resume() {
    let mut s = session();
    let (ticket, _) = s.reaction.observe(&context(8, 1), true, true, 0).unwrap();
    s.reaction.baseline =
        super::super::reaction_evidence::ReactionBaseline::capture(&context(7, 0));
    s.reaction.pause();
    assert!(s.reaction.baseline.is_none());
    assert!(reserve_reaction(&mut s, ticket, 2_000).is_none());
    s.clear_epoch_memory();
    assert!(s
        .reaction
        .observe(&context(9, 2), true, true, 2_000)
        .is_none());
    s.reaction.resume();
    // Events consumed while stopped must not be replayed as new instructions.
    assert!(s
        .reaction
        .observe(&context(9, 2), true, true, 2_000)
        .is_none());
    assert!(s
        .reaction
        .observe(&context(10, 3), true, true, 2_000)
        .is_some());
}

#[test]
fn automatic_planning_scope_cannot_control_player() {
    let mut s = session();
    s.frozen_scope = json!({
        "allow_chat": false,
        "permitted_methods": {"#01": ["player"], "#02": ["companion", "player"]}
    });
    assert!(available(&s));
    let scoped = companion_scope(&s.frozen_scope);
    assert_eq!(scoped["permitted_methods"], json!({"#02": ["companion"]}));
    assert_eq!(
        s.frozen_scope["permitted_methods"]["#01"],
        json!(["player"])
    );
    s.frozen_scope["permitted_methods"] = json!({"#01": ["player"]});
    assert!(!available(&s));
}

#[test]
fn stop_event_blocks_idle_reactions_until_a_new_player_command() {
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
    let mut s = session();
    // No model or chat side effects are needed to prove command/stop priority.
    s.frozen_scope["allow_chat"] = json!(false);
    s.endpoint = CoreEndpoint::Relay {
        hub_id: "hub".into(),
        core_token: String::new(),
        relay: Arc::clone(&service.relay),
    };
    let sid = s.g2a_session_id.clone();
    let s = Arc::new(Mutex::new(s));
    service
        .sessions
        .write()
        .unwrap()
        .insert("fixture".into(), Arc::clone(&s));
    service
        .g2a_index
        .write()
        .unwrap()
        .insert(sid.clone(), "fixture".into());
    service.handle_hub_event(
        "hub",
        json!({
            "session_id": sid, "event": "execution.stopped", "payload": {"epoch": 2}
        }),
    );
    assert!(s.lock().unwrap().reaction.paused);
    service.handle_hub_event(
        "hub",
        json!({
            "session_id": sid, "event": "context.push", "payload": context(8, 1)
        }),
    );
    assert_eq!(s.lock().unwrap().goal_generation, 0);
    let mut command = context(9, 2);
    command["player_command"] = json!("先停下看一下");
    service.handle_hub_event(
        "hub",
        json!({
            "session_id": sid, "event": "context.push", "payload": command
        }),
    );
    let s = s.lock().unwrap();
    assert!(!s.reaction.paused);
    assert_eq!(s.goal_generation, 1);
}

#[test]
fn reaction_failure_backoff_throttles_retries_until_player_command_resumes() {
    let mut s = session();
    let (ticket, delay0) = s
        .reaction
        .observe(&context(8, 1), true, true, 1_000)
        .unwrap();
    assert_eq!(delay0, 0);
    s.set_context(&context(8, 1));
    assert!(reserve_reaction(&mut s, ticket, 1_000).is_some());
    // Simulate a slow upstream failure completing at t = 4_500ms (after the 2_000ms start cooldown!).
    s.active_goal_round = 0;
    s.active_goal_objective = None;
    s.reaction.record_failure(4_500);

    // Next significant push at t = 5_000ms must wait out the remaining 9_500ms failure backoff, not 0ms!
    let (_, backoff_delay) = s
        .reaction
        .observe(&context(9, 2), true, true, 5_000)
        .unwrap();
    assert_eq!(backoff_delay, 9_500);

    // An explicit player command (`resume()`) clears failure backoff immediately.
    s.reaction.resume();
    let (_, resumed_delay) = s
        .reaction
        .observe(&context(10, 3), true, true, 5_100)
        .unwrap();
    assert_eq!(resumed_delay, 0);
}
