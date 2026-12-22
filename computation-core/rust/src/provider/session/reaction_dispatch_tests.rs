use super::super::reaction_tests::{accept_request, context, finish_plan, fixture, push_context};
use super::*;
use std::net::TcpListener;

#[test]
fn cooldown_revert_to_complete_baseline_does_not_start_a_reaction() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    push_context(&service, "baseline", context(7, 0));
    // Use a deterministic scheduling barrier for the in-cooldown event.
    let ticket = {
        let mut s = session.lock().unwrap();
        let (ticket, _) = s
            .reaction
            .observe(&context(8, 1), true, true, now_ms())
            .unwrap();
        s.reaction.baseline = s
            .context()
            .and_then(super::super::reaction_evidence::ReactionBaseline::capture);
        s.set_context(&context(8, 1));
        s.last_known_rev = 8;
        ticket
    };
    let mut reverted = context(9, 0);
    reverted.as_object_mut().unwrap().remove("extensions_data");
    push_context(&service, "quiet-revert", reverted);
    let mut s = session.lock().unwrap();
    assert_eq!(s.context().unwrap()["rev"], 9);
    assert!(reserve_reaction(&mut s, ticket, now_ms()).is_none());
    assert!(!s.reaction.has_pending());
    assert_eq!(s.goal_generation, 0);
    assert!(s.reaction.last_started_ms.is_none());
}

#[test]
fn reaction_invalid_revision_cannot_poison_context_or_start_a_command() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    push_context(&service, "baseline", context(7, 0));
    for (field, invalid) in [
        ("epoch", Value::Null),
        ("epoch", json!(0)),
        ("rev", json!(-1)),
        ("rev", json!("8")),
        ("rev", json!(0)),
    ] {
        let mut ctx = context(8, 1);
        ctx[field] = invalid;
        ctx["player_command"] = json!("do not run malformed commands");
        push_context(&service, "invalid", ctx);
        let s = session.lock().unwrap();
        assert_eq!(s.context().unwrap()["rev"], 7);
        assert_eq!(s.last_known_rev, 7);
        assert_eq!(s.goal_generation, 0);
    }
}

#[test]
fn reaction_refreshes_reserved_snapshot_and_evidence_before_inference() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let (service, session) = fixture(&listener);
    push_context(&service, "baseline", context(7, 0));
    // Reserve without launching the worker yet: a deterministic scheduling barrier.
    let (generation, old, baseline) = {
        let mut s = session.lock().unwrap();
        let (ticket, _) = s
            .reaction
            .observe(&context(8, 1), true, true, now_ms())
            .unwrap();
        s.reaction.baseline = s
            .context()
            .and_then(super::super::reaction_evidence::ReactionBaseline::capture);
        s.set_context(&context(8, 1));
        s.last_known_rev = 8;
        reserve_reaction(&mut s, ticket, now_ms()).unwrap()
    };
    push_context(&service, "newer-during-reservation", context(9, 2));
    let svc = Arc::clone(&service);
    let worker = std::thread::spawn(move || {
        svc.invoke_session_inner(
            "fixture",
            json!({"context": old, "trigger": "proactive"}),
            Some(generation),
            baseline,
        )
    });
    let (stream, _, data) = accept_request(&listener);
    assert_eq!(data["state_brief"]["phase"], 2);
    let feedback: Value =
        serde_json::from_str(data["active_goal"]["runtime_feedback"].as_str().unwrap()).unwrap();
    assert_eq!(feedback["reaction_observation"]["from_rev"], 7);
    assert_eq!(feedback["reaction_observation"]["to_rev"], 9);
    assert_eq!(feedback["reaction_observation"]["changes"][0]["after"], 2);
    finish_plan(
        stream,
        r#"{"steps":[],"reply_text":null,"goal_status":"completed"}"#,
    );
    assert_eq!(worker.join().unwrap().unwrap()["goal_status"], "completed");
    assert_eq!(session.lock().unwrap().cumulative_usage.billable_calls, 1);
}

#[test]
fn reaction_model_failure_is_visible_without_unsolicited_error_chat() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let (service, session) = fixture(&listener);
    let down = service.relay.subscribe_downlink("hub");
    push_context(&service, "baseline", context(7, 0));
    push_context(&service, "trigger", context(8, 1));
    let (stream, _, _) = accept_request(&listener);
    finish_plan(
        stream,
        "invalid model output with sensitive diagnostic text",
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let s = session.lock().unwrap();
        if let Some(activity) = s.activities.back() {
            assert_eq!(activity.goal_status, "failed");
            assert_eq!(activity.intent_summary, "proactive_planning_failed");
            break;
        }
        drop(s);
        assert!(Instant::now() < deadline, "failure not recorded");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        down.try_recv().is_err(),
        "autonomous model errors must not spam chat"
    );
}

#[test]
fn reaction_pending_and_reserved_work_survive_idle_eviction() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    push_context(&service, "baseline", context(7, 0));
    let ticket = {
        let mut s = session.lock().unwrap();
        let (ticket, _) = s
            .reaction
            .observe(&context(8, 1), true, true, now_ms())
            .unwrap();
        s.set_context(&context(8, 1));
        s.last_known_rev = 8;
        ticket
    };
    assert_eq!(service.evict_idle_sessions(0)["evicted_now"], 0);
    {
        let mut s = session.lock().unwrap();
        assert!(reserve_reaction(&mut s, ticket, now_ms()).is_some());
        assert_eq!(s.active_goals_in_flight, 0);
    }
    assert_eq!(service.evict_idle_sessions(0)["evicted_now"], 0);
    {
        let mut s = session.lock().unwrap();
        s.reaction.pause();
        interrupt_goal(&mut s);
    }
    assert_eq!(service.evict_idle_sessions(0)["evicted_now"], 1);
    assert!(session.lock().unwrap().context_evicted);
}

#[test]
fn reaction_stop_during_inference_discards_late_actions_and_chat() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let (service, session) = fixture(&listener);
    let down = service.relay.subscribe_downlink("hub");
    push_context(&service, "baseline", context(7, 0));
    push_context(&service, "trigger", context(8, 1));
    let (stream, _, _) = accept_request(&listener);
    service.handle_hub_event(
        "hub",
        json!({
            "session_id": "g2a-fixture", "event": "execution.stopped", "payload": {"epoch": 2}
        }),
    );
    finish_plan(
        stream,
        r##"{"steps":[["#01","companion",{}]],"reply_text":"我来补位。","goal_status":"completed"}"##,
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let s = session.lock().unwrap();
        if s.active_goals_in_flight == 0 {
            assert!(s.active_goal_objective.is_none());
            assert!(s.reaction.paused);
            break;
        }
        drop(s);
        assert!(
            Instant::now() < deadline,
            "stopped reaction did not release its flight"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        down.try_recv().is_err(),
        "late model output must not execute or speak"
    );
}

#[test]
fn reaction_does_not_restart_an_older_command_replayed_at_the_same_revision() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let (service, session) = fixture(&listener);
    push_context(&service, "baseline", context(7, 0));
    let mut first = context(7, 0);
    first["player_command"] = json!("first command");
    push_context(&service, "command-a", first.clone());
    let (first_stream, _, _) = accept_request(&listener);

    // The Hub can issue multiple explicit commands without advancing the game.
    let mut second = context(7, 0);
    second["player_command"] = json!("second command");
    push_context(&service, "command-b", second);
    let (second_stream, _, _) = accept_request(&listener);
    let generation = session.lock().unwrap().goal_generation;
    assert_eq!(generation, 2);

    push_context(&service, "command-a", first);
    {
        let s = session.lock().unwrap();
        assert_eq!(s.goal_generation, generation);
        assert_eq!(s.active_goal_objective.as_deref(), Some("second command"));
        assert_eq!(s.context().unwrap()["player_command"], "second command");
    }
    let done = r#"{"steps":[],"reply_text":null,"goal_status":"completed"}"#;
    finish_plan(first_stream, done);
    finish_plan(second_stream, done);
}

#[test]
fn replayed_stop_cannot_interrupt_a_fresh_command() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let (service, session) = fixture(&listener);
    push_context(&service, "baseline", context(7, 0));
    let stop = |id: &str| {
        service.handle_hub_event(
            "hub",
            json!({
                "session_id": "g2a-fixture", "event": "execution.stopped",
                "event_id": id, "payload": {"slot_id": "s1", "reason": "emergency_stop"}
            }),
        );
    };
    stop("stop-a");
    assert!(session.lock().unwrap().reaction.paused);

    let mut new = context(7, 0);
    new["player_command"] = json!("new command after stop");
    push_context(&service, "fresh-command", new);
    let (stream, _, _) = accept_request(&listener);
    let generation = session.lock().unwrap().goal_generation;

    stop("stop-a");
    {
        let s = session.lock().unwrap();
        assert_eq!(
            s.goal_generation, generation,
            "old stop replay killed the new goal"
        );
        assert_eq!(
            s.active_goal_objective.as_deref(),
            Some("new command after stop")
        );
        assert!(!s.reaction.paused);
    }

    // A separate intentional Stop must always work, even at the same rev.
    stop("stop-b");
    {
        let s = session.lock().unwrap();
        assert!(s.goal_generation > generation);
        assert!(s.active_goal_objective.is_none());
        assert!(s.reaction.paused);
    }
    finish_plan(
        stream,
        r#"{"steps":[],"reply_text":null,"goal_status":"completed"}"#,
    );
}

#[test]
fn hint_only_command_on_salt_trial_never_emits_queue_submit() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let (service, session) = fixture(&listener);
    {
        let mut s = session.lock().unwrap();
        s.frozen_scope = json!({
            "allow_chat": true,
            "permitted_methods": {"#40": ["player"]}
        });
        s.capabilities = vec![json!({
            "method_id": "#40",
            "name": "trial_action",
            "permitted_actors": ["player"],
            "default_policy": "allow",
            "params_schema": {
                "type": "object",
                "required": ["choice"],
                "additionalProperties": false,
                "properties": {"choice": {"type": "string", "enum": ["开滩", "固堤", "收盐"]}}
            }
        })];
    }
    let down = service.relay.subscribe_downlink("hub");
    let mut salt = json!({
        "slot_id": "slot-field-trials",
        "epoch": 2,
        "rev": 7,
        "active_methods": [{"method_id": "#40", "actor": "player", "readiness": "ready", "targets": []}],
        "state_brief": {
            "trial": {
                "id": "10-practice",
                "turn": 2,
                "remaining": 3,
                "status": "playing",
                "objective": "收盐两筐，还要在第三拍大潮前加固堤岸（固堤使堤=1）。早晒滩才能每拍结一筐。",
                "state": {"晒滩": 1, "结晶": 1, "筐": 1, "堤": 0, "倒灌": 0},
                "legal": ["开滩", "固堤", "收盐"]
            }
        },
        "player_command": "只给提示"
    });
    push_context(&service, "salt-hint-only", salt.clone());
    let (stream, _, prompt_data) = accept_request(&listener);
    assert_eq!(prompt_data["active_goal"]["max_steps_this_round"], 0);
    finish_plan(
        stream,
        r##"{"steps":[],"reply_text":"第 3 拍行动后截止，先固堤。","goal_status":"completed"}"##,
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut saw_chat = false;
    loop {
        if let Ok(raw) = down.recv_timeout(Duration::from_millis(20)) {
            let frame: Value = serde_json::from_str(&raw).unwrap();
            let op = frame["body"]["operation"].as_str().unwrap();
            assert_ne!(op, "queue.submit", "只给提示 must never send queue.submit");
            if op == "chat.send" {
                saw_chat = true;
                service
                    .relay
                    .handle_uplink(
                        "hub",
                        json!({
                            "kind": "reply",
                            "tunnel_req_id": frame["tunnel_req_id"],
                            "reply": {
                                "request_id": frame["body"]["request_id"],
                                "g2a_version": g2a_origin::G2A_WIRE_VERSION,
                                "acceptance": "accepted",
                                "result": {"delivered": true}
                            }
                        }),
                    )
                    .unwrap();
            }
        }
        if session.lock().unwrap().active_goals_in_flight == 0 && saw_chat {
            break;
        }
        assert!(Instant::now() < deadline, "hint-only turn did not finish");
    }

    // Even if an upstream model attempts to emit an action step under "只给提示", zero queue.submit frames leave.
    salt["rev"] = json!(8);
    salt["player_command"] = json!("只给提示，先别操作");
    push_context(&service, "salt-hint-rogue-step", salt.clone());
    let (stream2, _, prompt2) = accept_request(&listener);
    assert_eq!(prompt2["active_goal"]["max_steps_this_round"], 0);
    finish_plan(
        stream2,
        r##"{"steps":[["#40","player",{"choice":"固堤"}]],"reply_text":"先固堤","goal_status":"completed"}"##,
    );
    let deadline2 = Instant::now() + Duration::from_secs(5);
    while session.lock().unwrap().active_goals_in_flight > 0 {
        if let Ok(raw) = down.recv_timeout(Duration::from_millis(20)) {
            let frame: Value = serde_json::from_str(&raw).unwrap();
            let op = frame["body"]["operation"].as_str().unwrap();
            assert_ne!(op, "queue.submit");
            service
                .relay
                .handle_uplink(
                    "hub",
                    json!({
                        "kind": "reply",
                        "tunnel_req_id": frame["tunnel_req_id"],
                        "reply": {
                            "request_id": frame["body"]["request_id"],
                            "g2a_version": g2a_origin::G2A_WIRE_VERSION,
                            "acceptance": "accepted",
                            "result": if op == "chat.send" { json!({"delivered": true}) } else { salt.clone() }
                        }
                    }),
                )
                .unwrap();
        }
        assert!(Instant::now() < deadline2, "rogue hint turn did not finish");
    }
    while let Ok(raw) = down.try_recv() {
        let frame: Value = serde_json::from_str(&raw).unwrap();
        assert_ne!(frame["body"]["operation"], "queue.submit");
    }

    // Verify "只给提示" on periodic lamp trial also strips action budget and blocks rogue steps.
    let mut lamp = salt.clone();
    lamp["state_brief"]["trial"] = json!({
        "id": "08-practice",
        "turn": 1,
        "remaining": 2,
        "status": "playing",
        "objective": "巡灯的两拍周期中有一拍熄灭。第一拍读到的状态将在第三拍重现；只在熄灭时上梯。",
        "state": {"读灯": 1, "梯": 0, "灼伤": 0},
        "legal": ["观灯", "巡查", "登梯"],
        "visible_phase": {
            "kind": "periodic_phase_v1",
            "for_turn": 1,
            "gauge": "读灯",
            "unread_value": -1,
            "period": 2,
            "safe_value": 0,
            "hazard_value": 1,
            "reading": 1,
            "wait_clears_reading": true,
            "sample_choice": "观灯",
            "wait_choice": "巡查",
            "act_choice": "登梯",
            "check_phase": "after_action"
        }
    });
    for (rev, command) in [
        (9, "我自己操作，你只给我提示。"),
        (10, "我自己来，只给提示！"),
    ] {
        lamp["rev"] = json!(rev);
        lamp["player_command"] = json!(command);
        push_context(&service, &format!("lamp-hint-only-{rev}"), lamp.clone());
        let (stream3, _, prompt3) = accept_request(&listener);
        assert_eq!(prompt3["active_goal"]["max_steps_this_round"], 0);
        finish_plan(
            stream3,
            r##"{"steps":[["#40","player",{"choice":"登梯"}]],"reply_text":"本拍熄灭，现在可以登梯。","goal_status":"completed"}"##,
        );
        let deadline3 = Instant::now() + Duration::from_secs(5);
        while session.lock().unwrap().active_goals_in_flight > 0 {
            if let Ok(raw) = down.recv_timeout(Duration::from_millis(20)) {
                let frame: Value = serde_json::from_str(&raw).unwrap();
                let op = frame["body"]["operation"].as_str().unwrap();
                assert_ne!(op, "queue.submit");
                service
                .relay
                .handle_uplink(
                    "hub",
                    json!({
                        "kind": "reply",
                        "tunnel_req_id": frame["tunnel_req_id"],
                        "reply": {
                            "request_id": frame["body"]["request_id"],
                            "g2a_version": g2a_origin::G2A_WIRE_VERSION,
                            "acceptance": "accepted",
                            "result": if op == "chat.send" { json!({"delivered": true}) } else { lamp.clone() }
                        }
                    }),
                )
                .unwrap();
            }
            assert!(Instant::now() < deadline3, "lamp hint turn did not finish");
        }
        while let Ok(raw) = down.try_recv() {
            let frame: Value = serde_json::from_str(&raw).unwrap();
            assert_ne!(frame["body"]["operation"], "queue.submit");
        }
    }
}
