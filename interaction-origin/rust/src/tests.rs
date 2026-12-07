use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use transport::LoopbackExecuteListener;

fn read_one_http(reader: &mut BufReader<TcpStream>) -> (String, String) {
    let mut status = String::new();
    reader.read_line(&mut status).unwrap();
    let mut cl = 0usize;
    loop {
        let mut h = String::new();
        reader.read_line(&mut h).unwrap();
        let t = h.trim_end_matches(['\r', '\n']);
        if t.is_empty() {
            break;
        }
        if let Some((k, v)) = t.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                cl = v.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut body = vec![0u8; cl];
    reader.read_exact(&mut body).unwrap();
    (status, String::from_utf8(body).unwrap())
}

#[test]
fn golden_jcs_sha256_and_utf16_surrogate_parity() {
    let mut args = JsonObject::new();
    args.insert("qty".to_owned(), JsonValue::from(20.0));
    args.insert("item".to_owned(), JsonValue::from("timber"));
    let mut step = JsonObject::new();
    step.insert("args".to_owned(), JsonValue::Object(args));
    step.insert("step_index".to_owned(), JsonValue::from(0i64));
    let mut doc = JsonObject::new();
    doc.insert(
        "steps".to_owned(),
        JsonValue::Array(vec![JsonValue::Object(step)]),
    );
    doc.insert("queue_id".to_owned(), JsonValue::from("Q-205"));
    doc.insert("session_id".to_owned(), JsonValue::from("sess-1"));

    let d = digest_sha256("g2a.confirm.v1", &JsonValue::Object(doc)).unwrap();
    assert_eq!(
        d,
        "sha256:8d8634fd72ae48e655a9151e50b06a3e1095e753cacb2c293706e59af1b9ccd8"
    );

    // Duplicate key & lone surrogate rejection
    assert!(jcs::parse_strict_json(r#"{"a":1,"a":2}"#).is_err());
    assert!(jcs::parse_strict_json(r#"{"bad":"\uD83D"}"#).is_err());

    // UTF-16 code-unit order:😀 (0xD83D 0xDE00) sorts BEFORE U+E000 (0xE000)!
    let parsed = jcs::parse_strict_json(r#"{"\uE000":"bmp","\uD83D\uDE00":"astral"}"#).unwrap();
    assert_eq!(
        canonicalize_utf8(&parsed).unwrap(),
        "{\"😀\":\"astral\",\"\u{E000}\":\"bmp\"}"
    );
}

#[test]
fn origin_sdk_crowd_sorting_schema_validation_extensions_and_keepalive_listener() {
    let posts: Arc<Mutex<Vec<(String, JsonValue)>>> = Arc::new(Mutex::new(Vec::new()));
    let posts_c = Arc::clone(&posts);
    let cancelled = Arc::new(AtomicBool::new(false));
    let cancelled_c = Arc::clone(&cancelled);

    let sdk = Arc::new(OriginSdk::new(
        "slot-rust-test",
        "companion",
        "player_metered",
        "room-1",
        "faction-blue",
        Box::new(move |op, payload| {
            posts_c
                .lock()
                .unwrap()
                .push((op.to_owned(), payload.clone()));
        }),
    ));

    sdk.bind_actor_subject("companion");
    let mut qty_spec = JsonObject::new();
    qty_spec.insert("type".to_owned(), JsonValue::from("integer"));
    qty_spec.insert("minimum".to_owned(), JsonValue::from(1i64));
    qty_spec.insert("maximum".to_owned(), JsonValue::from(50i64));
    let mut props = JsonObject::new();
    props.insert("qty".to_owned(), JsonValue::Object(qty_spec));
    let mut schema = JsonObject::new();
    schema.insert("type".to_owned(), JsonValue::from("object"));
    schema.insert(
        "required".to_owned(),
        JsonValue::Array(vec![JsonValue::from("qty")]),
    );
    schema.insert("additionalProperties".to_owned(), JsonValue::from(false));
    schema.insert("properties".to_owned(), JsonValue::Object(props));

    sdk.register_capability(
        CapabilityEntry {
            method_id: "#01".to_owned(),
            name: "haul_wood".to_owned(),
            description: "Haul wood".to_owned(),
            permitted_actors: vec!["companion".to_owned()],
            params_schema: schema,
            sustained: true,
            risk_flags: vec![],
            default_policy: "allow".to_owned(),
        },
        Box::new(move |_, _, _| {
            let c = Arc::clone(&cancelled_c);
            EffectOutcome::StartedExecuting(Box::new(move || c.store(true, Ordering::SeqCst)))
        }),
    );

    sdk.bind_state_module(
        "yard",
        || {
            let mut b = JsonObject::new();
            b.insert("stacks".to_owned(), JsonValue::from(3i64));
            b
        },
        || {
            let mut targets = Vec::new();
            for i in 0..35 {
                targets.push(TargetCandidate {
                    target_id: format!("pile_{i:02}"),
                    label: "Wood Pile".to_owned(),
                    readiness: "staged".to_owned(),
                    prerequisite_hint: None,
                    actor_anchor: Some("18.0m".to_owned()),
                    player_anchor: None,
                    alert_tag: None,
                });
            }
            targets.push(TargetCandidate {
                target_id: "sawmill_alert".to_owned(),
                label: "Halted Sawmill".to_owned(),
                readiness: "staged".to_owned(),
                prerequisite_hint: None,
                actor_anchor: Some("12.0m".to_owned()),
                player_anchor: None,
                alert_tag: Some("halted_no_logs".to_owned()),
            });
            targets.push(TargetCandidate {
                target_id: "pile_pointed".to_owned(),
                label: "Pointed Pile".to_owned(),
                readiness: "ready".to_owned(),
                prerequisite_hint: None,
                actor_anchor: Some("4.0m".to_owned()),
                player_anchor: Some("pointed_ray 4.0m".to_owned()),
                alert_tag: None,
            });
            vec![ActiveMethodGrant {
                method_id: "#01".to_owned(),
                actor: "companion".to_owned(),
                readiness: "staged".to_owned(),
                targets,
            }]
        },
    );

    let mut ext_payload = JsonObject::new();
    ext_payload.insert("blueprint".to_owned(), JsonValue::from("mill_v2"));
    sdk.attach_extension_data("org.g2a.sim.batch_blueprint.v1", ext_payload, false)
        .unwrap();

    sdk.publish_capabilities_and_baseline(SlotPublishOptions {
        origin_execute_url: transport::PULL_EXECUTE_SENTINEL.to_owned(),
        shared_cooldown_ms: 500,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(posts.lock().unwrap().len(), 2);
    assert!(!sdk.flush_dirty_sync(false).unwrap()); // Zero-change zero-packet!

    // Schema validation rejects out-of-range qty=999
    let mut bad_args = JsonObject::new();
    bad_args.insert("qty".to_owned(), JsonValue::from(999i64));
    let bad_rep = sdk.handle_origin_execute(&OriginExecuteRequest {
        slot_id: "slot-rust-test".to_owned(),
        epoch: 1,
        kind: "invoke".to_owned(),
        execution_id: "ex-bad".to_owned(),
        method_id: Some("#01".to_owned()),
        actor: Some("companion".to_owned()),
        args: bad_args,
    });
    let bad_rep = bad_rep.unwrap_err();
    assert_eq!(bad_rep.code, "invalid_arguments");
    assert_eq!(bad_rep.message, "above_maximum:qty");

    // Verify Pose3D 360-degree yaw-relative deictics
    let p_pose = Pose3D {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        yaw_deg: 0.0,
    };
    let t_right = Pose3D {
        x: 3.0,
        y: 0.0,
        z: 0.0,
        yaw_deg: 0.0,
    };
    assert_eq!(
        p_pose.format_player_deictic_anchor(&t_right, false),
        "right 3.0m"
    );

    // Verify live HTTP/1.1 Keep-Alive LoopbackExecuteListener + constant-time Bearer token check
    let listener = LoopbackExecuteListener::start(Arc::clone(&sdk), 0, "rs-secret").unwrap();
    let port: u16 = listener
        .execute_url()
        .strip_prefix("http://127.0.0.1:")
        .unwrap()
        .split('/')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let mut tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let body = r##"{"g2a_version":"0.0.1","request_id":"r1","timestamp_ms":1,"operation":"origin.execute","payload":{"slot_id":"slot-rust-test","epoch":1,"kind":"invoke","execution_id":"ex-ka-1","method_id":"#01","actor":"companion","args":{"qty":10}},"extensions":{}}"##;
    let req1 = format!(
            "POST /g2a/v1/origin/execute HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer wrong\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
    tcp.write_all(req1.as_bytes()).unwrap();
    let mut reader = BufReader::new(tcp.try_clone().unwrap());
    let (st1, _) = read_one_http(&mut reader);
    assert!(st1.starts_with("HTTP/1.1 401"));

    // Reuse SAME Keep-Alive socket with valid token!
    let req2 = format!(
            "POST /g2a/v1/origin/execute HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer rs-secret\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
    tcp.write_all(req2.as_bytes()).unwrap();
    let (st2, body2) = read_one_http(&mut reader);
    assert!(st2.starts_with("HTTP/1.1 200"));
    assert!(body2.contains("\"executing\""));

    let c_rep = sdk.cancel_in_flight_step("ex-ka-1");
    assert_eq!(c_rep.state, "cancelled");
    assert!(cancelled.load(Ordering::SeqCst));

    // Verify complete_steps_batch coalesces multiple sustained settlements into a single origin.sync delta frame
    let mut ok_args = JsonObject::new();
    ok_args.insert("qty".to_owned(), JsonValue::from(5i64));
    for eid in ["ex-rs-b1", "ex-rs-b2"] {
        let r = sdk.handle_origin_execute(&OriginExecuteRequest {
            slot_id: "slot-rust-test".to_owned(),
            epoch: 1,
            kind: "invoke".to_owned(),
            execution_id: eid.to_owned(),
            method_id: Some("#01".to_owned()),
            actor: Some("companion".to_owned()),
            args: ok_args.clone(),
        });
        assert_eq!(r.unwrap().state, "executing");
    }
    let posts_before = posts.lock().unwrap().len();
    let batch_n = sdk.complete_steps_batch(&[
        ("ex-rs-b1".to_owned(), true, None, None),
        (
            "ex-rs-b2".to_owned(),
            false,
            None,
            Some("cart_full".to_owned()),
        ),
    ]);
    assert_eq!(batch_n, 2);
    let locked_posts = posts.lock().unwrap();
    assert_eq!(locked_posts.len() - posts_before, 1);
    let last_sync_wire = jcs::canonicalize_utf8(&locked_posts.last().unwrap().1).unwrap();
    assert!(last_sync_wire.contains("\"ex-rs-b1\""));
    assert!(last_sync_wire.contains("\"ex-rs-b2\""));
    drop(locked_posts);

    // Verify multimodal refs, allowed_timeline_tags sync, & OriginMetrics
    let mut vref = JsonObject::new();
    vref.insert("frame_id".to_owned(), JsonValue::from("vf-rs-1"));
    sdk.attach_visual_frame(vref, false).unwrap();
    sdk.set_allowed_timeline_tags(vec!["branch_rust".to_owned()], true)
        .unwrap();
    assert!(!sdk.flush_dirty_sync(false).unwrap());
    let m = sdk.metrics();
    assert!(
        m.frames_synced >= 3
            && m.zero_change_skips >= 2
            && m.steps_settled_batch == 2
            && m.steps_cancelled == 1
    );
}

#[test]
fn origin_sdk_fallible_transport_resyncs_on_stale_context_preserving_settled() {
    use std::sync::atomic::AtomicUsize;
    use std::sync::{Arc, Mutex};

    // 0 = OK, 1 = transient 503 unavailable, 2 = reject next delta sync with 409 stale_context
    let mode = Arc::new(AtomicUsize::new(0));
    let mode_cl = Arc::clone(&mode);
    let posts: Arc<Mutex<Vec<(String, JsonValue)>>> = Arc::new(Mutex::new(Vec::new()));
    let posts_cl = Arc::clone(&posts);

    let sdk = OriginSdk::new_fallible(
        "slot-rust-resync",
        "companion",
        "player_byok",
        "room_1",
        "fac_1",
        Box::new(move |op, payload| {
            let cur = mode_cl.load(Ordering::SeqCst);
            if cur == 1 {
                return Err("Hub HTTP 503: unavailable".to_owned());
            }
            if cur == 2 && op == "origin.sync" {
                let is_delta = payload
                    .as_object()
                    .and_then(|o| o.get("mode"))
                    .and_then(JsonValue::as_str)
                    == Some("delta");
                if is_delta {
                    mode_cl.store(0, Ordering::SeqCst);
                    return Err("Hub HTTP 409: stale_context (base_rev mismatch)".to_owned());
                }
            }
            posts_cl
                .lock()
                .unwrap()
                .push((op.to_owned(), payload.clone()));
            Ok(())
        }),
    );

    sdk.bind_actor_subject("companion");
    sdk.register_capability(
        CapabilityEntry {
            method_id: "#01".to_owned(),
            name: "hold_valve".to_owned(),
            description: "Hold pressure valve".to_owned(),
            permitted_actors: vec!["companion".to_owned()],
            params_schema: JsonObject::new(),
            sustained: true,
            risk_flags: vec![],
            default_policy: "allow".to_owned(),
        },
        Box::new(|_, _, _| EffectOutcome::StartedExecuting(Box::new(|| {}))),
    );
    sdk.bind_state_module(
        "boiler",
        || {
            let mut m = JsonObject::new();
            m.insert("psi".to_owned(), JsonValue::from(120i64));
            m
        },
        || {
            vec![ActiveMethodGrant {
                method_id: "#01".to_owned(),
                actor: "companion".to_owned(),
                readiness: "ready".to_owned(),
                targets: Vec::new(),
            }]
        },
    );
    sdk.publish_capabilities_and_baseline(SlotPublishOptions::default())
        .unwrap();
    assert_eq!(sdk.state.lock().unwrap().current_rev, 1);

    let rep = sdk.handle_origin_execute(&OriginExecuteRequest {
        slot_id: "slot-rust-resync".to_owned(),
        epoch: 1,
        kind: "invoke".to_owned(),
        execution_id: "ex-fallible-1".to_owned(),
        method_id: Some("#01".to_owned()),
        actor: Some("companion".to_owned()),
        args: JsonObject::new(),
    });
    assert_eq!(rep.unwrap().state, "executing");

    // 1. Transient 503 failure rolls back rev & preserves settled execution in pending_settled!
    mode.store(1, Ordering::SeqCst);
    sdk.complete_step("ex-fallible-1", true, None, None);
    assert_eq!(sdk.state.lock().unwrap().current_rev, 1);

    // 2. Subsequent delta sync encounters 409 stale_context -> auto-heals via origin.capabilities + full sync!
    mode.store(2, Ordering::SeqCst);
    assert!(sdk.flush_dirty_sync(true).unwrap());

    let locked = posts.lock().unwrap();
    assert!(locked.len() >= 4);
    let resub_cap = &locked[locked.len() - 2];
    let resub_full = &locked[locked.len() - 1];
    assert_eq!(resub_cap.0, "origin.capabilities");
    assert_eq!(resub_full.0, "origin.sync");
    let full_wire = jcs::canonicalize_utf8(&resub_full.1).unwrap();
    assert!(full_wire.contains("\"mode\":\"full\""));
    assert!(full_wire.contains("\"ex-fallible-1\""));
    assert!(full_wire.contains("\"succeeded\""));
    drop(locked);

    // 3. Verify fluent SchemaBuilder & StepExecutionToken handle
    let arc_sdk = Arc::new(sdk);
    let built_schema = SchemaBuilder::object()
        .string_enum("stance", &["guard", "sprint"], true)
        .integer("level", true, Some(1), Some(10))
        .boolean("quiet", false)
        .build();
    arc_sdk.register_capability(
        CapabilityEntry {
            method_id: "#02".to_owned(),
            name: "set_stance".to_owned(),
            description: "Set stance".to_owned(),
            permitted_actors: vec!["companion".to_owned()],
            params_schema: built_schema,
            sustained: true,
            risk_flags: vec![],
            default_policy: "allow".to_owned(),
        },
        Box::new(|_, _, _| EffectOutcome::StartedExecuting(Box::new(|| {}))),
    );
    let mut ok_stance = JsonObject::new();
    ok_stance.insert("stance".to_owned(), JsonValue::from("guard"));
    ok_stance.insert("level".to_owned(), JsonValue::from(5i64));
    let st_rep = arc_sdk.handle_origin_execute(&OriginExecuteRequest {
        slot_id: "slot-rust-resync".to_owned(),
        epoch: 1,
        kind: "invoke".to_owned(),
        execution_id: "ex-tok-rs".to_owned(),
        method_id: Some("#02".to_owned()),
        actor: Some("companion".to_owned()),
        args: ok_stance,
    });
    assert_eq!(st_rep.unwrap().state, "executing");
    let tok_rs = arc_sdk.step_token("ex-tok-rs");
    assert!(tok_rs.is_in_flight());
    tok_rs.complete_succeeded(None);
    assert!(!tok_rs.is_in_flight());
}
