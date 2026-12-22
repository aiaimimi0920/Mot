use super::fixture::{db_path, Mock};
use g2a_companion_core::{agent::Agent, memory::Memory};
use serde_json::json;

#[test]
fn a_newer_answer_prevents_older_advice_without_counting_as_a_tick() {
    for op in ["ask_next", "observe"] {
        let h = Mock::default();
        let mut a = Agent::new(h.clone(), "trial".into(), Memory(db_path()), None)
            .local_policy(false, false);
        a.command(&json!({"op":"open"})).unwrap();
        let set = |epoch, rev, turn, choice: &str| {
            let mut d = h.0.borrow_mut();
            d.view["epoch"] = json!(epoch);
            d.view["rev"] = json!(rev);
            let trial = &mut d.view["state_brief"]["trial"];
            trial["turn"] = json!(turn);
            trial["legal"] = json!([choice]);
        };
        let observe = json!({"op":"observe"});
        let ask = json!({"op":"ask_next"});
        let first = a.command(&observe).unwrap();
        assert!(first["suggestion"]["ticket"].is_string());
        set(1, 3, 1, "登站");
        let answer = a.command(&ask).unwrap();
        assert_eq!(answer["choice"], "登站");
        assert!(answer.get("ticket").is_none());
        for (rev, turn) in [(2, 1), (4, 0)] {
            set(1, rev, turn, "校表");
            assert_eq!(a.command(&json!({"op":op})), Err("stale_context"));
        }
        assert_eq!(
            a.command(&json!({"op":"decline","ticket":first["suggestion"]["ticket"]})),
            Err("no_suggestion")
        );
        set(1, 3, 1, "登站");
        let current = a.command(&observe).unwrap();
        assert_eq!(current["delta"], "adjacent_turn");
        assert_eq!(current["suggestion"]["choice"], answer["choice"]);
        set(2, 1, 0, "校表");
        assert_eq!(a.command(&ask).unwrap()["choice"], "校表");
        assert_eq!(a.command(&observe).unwrap()["delta"], "first_frame");
        assert!(h.0.borrow().calls.iter().all(|(op, _)| matches!(
            op.as_str(),
            "session.authorize" | "session.heartbeat" | "context.pull"
        )));
    }
}

#[test]
fn snapshot_consumers_reject_delayed_frames_and_accept_scene_and_session_reset() {
    for read_only in [false, true] {
        let h = Mock::default();
        if read_only {
            let mut d = h.0.borrow_mut();
            d.auth["frozen_scope"]["allow_chat"] = json!(false);
            d.auth["frozen_scope"]["permitted_methods"] = json!({});
            super::fixture::seal(&mut d.auth);
            d.view["active_methods"] = json!([]);
        }
        let mut a = Agent::new(h.clone(), "trial".into(), Memory(db_path()), None)
            .local_policy(read_only, !read_only);
        let open = json!({"op":"open"});
        let observe = json!({"op":"observe"});
        let set = |epoch, rev, turn| {
            let mut d = h.0.borrow_mut();
            d.view["epoch"] = json!(epoch);
            d.view["rev"] = json!(rev);
            d.view["state_brief"]["trial"]["turn"] = json!(turn);
        };
        a.command(&open).unwrap();
        set(1, 3, 2);
        a.command(&observe).unwrap();
        let delayed = if read_only {
            vec!["observe"]
        } else {
            vec!["ask_retry", "review_learning", "decide_learning"]
        };
        for op in delayed {
            for (rev, turn) in [(2, 2), (4, 1)] {
                set(1, rev, turn);
                assert_eq!(a.command(&json!({"op":op})), Err("stale_context"), "{op}");
            }
        }
        set(1, 3, 2);
        assert_eq!(a.command(&observe).unwrap()["rev"], 3);
        set(2, 1, 0);
        assert_eq!(a.command(&observe).unwrap()["epoch"], 2);
        set(1, 50, 49);
        assert_eq!(a.command(&observe), Err("stale_context"));
        a.command(&json!({"op":"close"})).unwrap();
        a.command(&open).unwrap();
        set(1, 1, 0);
        assert_eq!(a.command(&observe).unwrap()["epoch"], 1);
        assert!(h
            .0
            .borrow()
            .calls
            .iter()
            .all(|(op, _)| !matches!(op.as_str(), "queue.submit" | "chat.send")));
    }
}

#[test]
fn newer_learning_view_does_not_allow_confirmation_from_a_delayed_board() {
    let h = Mock::default();
    let mut a =
        Agent::new(h.clone(), "trial".into(), Memory(db_path()), None).local_policy(false, true);
    a.command(&json!({"op":"open"})).unwrap();
    let first = a.command(&json!({"op":"observe"})).unwrap();
    let ticket = &first["suggestion"]["ticket"];
    assert!(ticket.is_string());
    let original = h.0.borrow().view.clone();
    h.0.borrow_mut().view["rev"] = json!(3);
    a.command(&json!({"op":"review_learning"})).unwrap();
    h.0.borrow_mut().view = original;
    let result = a.command(&json!({"op":"confirm","ticket":ticket}));
    assert!(
        matches!(result, Err("stale_context" | "no_suggestion")),
        "{result:?}"
    );
    assert!(h
        .0
        .borrow()
        .calls
        .iter()
        .all(|(op, _)| op != "queue.submit"));
}
#[test]
fn projected_choices_keep_schema_order_and_exact_strings() {
    use super::fixture::{seal, wire};
    use g2a_companion_core::context::Scope;
    use g2a_origin::jcs::{digest_sha256, parse_strict_json};

    let (mut auth, mut view) = wire();
    let quoted = r#"取"样\本🚀"#;
    let caps = &mut auth["capability_table"];
    caps[0]["params_schema"]["properties"]["choice"]["enum"] = json!(["等待", quoted]);
    let digest =
        digest_sha256("g2a.cap.v1", &parse_strict_json(&caps.to_string()).unwrap()).unwrap();
    auth["capability_table_digest"] = json!(digest);
    auth["frozen_scope"]["capability_table_digest"] = json!(digest);
    view["capability_table_digest"] = json!(digest);
    seal(&mut auth);
    let scope = Scope::authorized("trial", &auth).unwrap();
    view["state_brief"]["trial"]["legal"] = json!(["未授权", quoted, "等待", quoted]);
    assert_eq!(scope.project(&view).unwrap().legal, [quoted, "等待"]);
    for bad in [json!("换\n行"), json!("长".repeat(65)), json!(42)] {
        view["state_brief"]["trial"]["legal"] = json!([quoted, bad]);
        assert_eq!(scope.project(&view), Err("invalid_choice"));
    }
}

#[test]
#[ignore = "manual paired release measurement, no timing threshold"]
fn measure_trial_choices() {
    use g2a_companion_core::context::Scope;
    use std::{hint::black_box, time::Instant};

    fn median_ns<T>(count: u128, mut run: impl FnMut() -> T) -> u128 {
        for _ in 0..100 {
            black_box(run());
        }
        let mut samples = [0; 9];
        for sample in &mut samples {
            let start = Instant::now();
            for _ in 0..count {
                black_box(run());
            }
            *sample = start.elapsed().as_nanos() / count;
        }
        samples.sort_unstable();
        samples[4]
    }

    for (size, count) in [(2, 4000), (16, 1000), (128, 150)] {
        let h = Mock::default();
        let choices: Vec<_> = (0..size).map(|i| format!("选项{i}")).collect();
        h.0.borrow_mut().view["state_brief"]["trial"]["legal"] = json!(choices);
        let view = h.0.borrow().view.clone();
        let scope = Scope::authorized("trial", &h.0.borrow().auth).unwrap();
        assert_eq!(scope.project(&view).unwrap().legal, choices);
        let project = median_ns(count, || scope.project(black_box(&view)).unwrap());
        let mut a = Agent::new(h.clone(), "trial".into(), Memory(db_path()), None)
            .local_policy(false, false);
        a.command(&json!({"op":"open"})).unwrap();
        let ask = json!({"op":"ask_next"});
        let answer = a.command(&ask).unwrap();
        assert_eq!(answer["choice"], choices[0]);
        let command = median_ns(count, || {
            h.0.borrow_mut().calls.clear();
            a.command(black_box(&ask)).unwrap()
        });
        assert_eq!(a.command(&ask).unwrap(), answer);
        println!("choices={size} n={count} project_ns={project} ask_next_ns={command}");
    }
}

#[test]
fn repair_before_refill_needs_current_evidence() {
    let h = Mock::default();
    let path = db_path();
    let mut a = Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None)
        .local_policy(false, false);
    let ask = json!({"op":"ask_next"});
    a.command(&json!({"op":"open"})).unwrap();
    let rule = "首拍刺孔后每拍流失两气；堵漏后可以重新充气，满五气方可起浮。";
    let sample = json!({"turn":2,"status":"playing","objective":rule,"remaining":4,
        "legal":["充气","堵孔"],"state":{"气":4,"孔":1,"起浮":0}});
    let set = |rev, t| {
        let mut d = h.0.borrow_mut();
        d.view["rev"] = json!(rev);
        d.view["state_brief"]["trial"] = t;
    };
    set(3, sample.clone());
    assert_eq!(a.command(&ask).unwrap()["choice"], "堵孔");
    a.command(&json!({"op":"observe"})).unwrap();
    for (key, value) in [
        ("state", json!({"气":4,"起浮":0})),
        ("state", json!({"气":4,"孔":0,"起浮":0})),
        ("legal", json!(["充气"])),
        ("objective", json!(rule.replace("五气", "四气"))),
        ("remaining", json!(2)),
    ] {
        let mut next = sample.clone();
        next[key] = value;
        set(4, next);
        assert!(a.command(&ask).unwrap()["choice"].is_null());
    }
    set(2, sample);
    assert_eq!(a.command(&ask), Err("stale_context"));
    assert!(h
        .0
        .borrow()
        .calls
        .iter()
        .all(|(op, _)| op != "queue.submit" && op != "chat.send"));
    assert!(!path.exists());
}

#[test]
fn next_step_tracks_public_stage_and_style_without_sending_or_minting_a_ticket() {
    let h = Mock::default();
    let path = db_path();
    let mut a = Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None);
    let ask = json!({"op":"ask_next"});
    a.command(&json!({"op":"open"})).unwrap();
    a.command(&json!({"op":"presence","value":"timely"}))
        .unwrap();
    for (turn, choice) in [(0, "校表"), (1, "登站")] {
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(turn + 1);
            let t = &mut d.view["state_brief"]["trial"];
            t["objective"] = json!("气压表可能有偏差，确定绳长");
            t["turn"] = json!(turn);
            t["state"] = json!({"站":0,"表":if turn==0 {-1}else{1},"_hidden":"PRIVATE"});
            t["legal"] = json!(["登站", "校表"]);
        }
        if turn == 1 {
            a.command(&json!({"op":"remember","key":"style","value":"quiet","consent":true}))
                .unwrap();
        }
        let count = h.0.borrow().calls.len();
        let answer = a.command(&ask).unwrap();
        assert_eq!(answer["choice"], choice);
        assert!(answer["why"].as_str().unwrap().contains(if turn == 0 {
            "偏差"
        } else {
            "表值是 1"
        }));
        assert_eq!(
            answer["reply"],
            if turn == 0 {
                "我陪你看着，走哪一步由你定。"
            } else {
                "你来选。"
            }
        );
        assert!(answer.get("ticket").is_none() && !answer.to_string().contains("PRIVATE"));
        assert_eq!(a.command(&ask).unwrap(), answer);
        assert!(h.0.borrow().calls[count..]
            .iter()
            .all(|(op, _)| matches!(op.as_str(), "session.heartbeat" | "context.pull")));
        if turn == 0 {
            assert!(!path.exists());
            assert_eq!(
                a.command(&json!({"op":"confirm","ticket":"unused"}))
                    .unwrap_err(),
                "no_suggestion"
            );
        }
        let observed = a.command(&json!({"op":"observe"})).unwrap();
        assert_eq!(observed["suggestion"]["explanation"], answer["why"]);
        if turn == 0 {
            assert_eq!(observed["chat_delivered"], true);
        }
    }
    a.command(&json!({"op":"mute_round"})).unwrap();
    let muted = a.command(&ask).unwrap();
    assert_eq!(muted["choice"], "登站");
    assert!(muted["reply"].is_null());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn no_legal_next_step_and_no_cached_reply_after_close() {
    let h = Mock::default();
    let path = db_path();
    let mut a = Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None)
        .local_policy(false, false);
    let ask = json!({"op":"ask_next"});
    a.command(&json!({"op":"open"})).unwrap();
    assert!(a.command(&ask).unwrap()["choice"].is_string());
    h.0.borrow_mut().view["state_brief"]["trial"]["legal"] = json!([]);
    let none = a.command(&ask).unwrap();
    assert!(none["choice"].is_null() && none["why"].as_str().unwrap().contains("没有"));
    a.command(&json!({"op":"close"})).unwrap();
    let calls = h.0.borrow().calls.len();
    assert_eq!(a.command(&ask).unwrap_err(), "not_connected");
    assert_eq!(h.0.borrow().calls.len(), calls);
    assert!(!path.exists());
}

#[test]
fn repair_acknowledgment_never_crosses_public_scene_boundaries() {
    use serde_json::Value;

    for (scene, expected) in [
        (json!("09-09"), "visible_repair"),
        (json!("09-10"), "public_turn_advanced"),
        (Value::Null, "public_turn_advanced"),
    ] {
        let h = Mock::default();
        let path = db_path();
        let mut a = Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None)
            .local_policy(false, false);
        a.command(&json!({"op":"open"})).unwrap();
        let observe = json!({"op":"observe"});
        let rule = "首拍刺孔后每拍流失一气；堵漏后可以重新充气，满四气方可起浮。";
        let set = |rev, turn, id: &Value, hole| {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(rev);
            d.view["state_brief"]["trial"] = json!({
                "id":id, "turn":turn, "status":"playing", "objective":rule, "remaining":5-turn,
                "legal":["充气"], "state":{"气":2,"孔":hole,"起浮":0}
            });
        };
        set(2, 1, &json!("09-09"), 1);
        // Record the first reading quietly to avoid a welcome-message cooldown.
        assert!(a.command(&observe).unwrap()["companion"].is_null());
        a.command(&json!({"op":"presence","value":"timely"}))
            .unwrap();
        set(3, 2, &scene, 0);
        let out = a.command(&observe).unwrap();
        assert_eq!(out["companion"]["reason"], expected, "{scene}: {out}");
        assert_eq!(out["chat_delivered"], true);
        assert!(a.command(&observe).unwrap()["companion"].is_null());
        let calls = &h.0.borrow().calls;
        assert_eq!(calls.iter().filter(|(op, _)| op == "chat.send").count(), 1);
        assert!(!calls.iter().any(|(op, _)| op.starts_with("queue.")));
        assert!(!path.exists());
    }
}
