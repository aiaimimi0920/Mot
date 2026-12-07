use super::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

fn sdk(transport: FallibleTransportFn) -> Arc<OriginSdk> {
    Arc::new(OriginSdk::new_fallible(
        "slot",
        "companion",
        "player_metered",
        "",
        "",
        transport,
    ))
}

fn request(id: &str) -> OriginExecuteRequest {
    OriginExecuteRequest {
        slot_id: "slot".into(),
        epoch: 1,
        kind: "invoke".into(),
        execution_id: id.into(),
        method_id: Some("#01".into()),
        actor: Some("companion".into()),
        args: JsonObject::new(),
    }
}

fn register(sdk: &OriginSdk, handler: DomainEffectHandler) {
    sdk.bind_actor_subject("companion");
    sdk.register_capability(
        CapabilityEntry {
            method_id: "#01".into(),
            name: "test".into(),
            description: "test".into(),
            permitted_actors: vec!["companion".into()],
            params_schema: JsonObject::new(),
            sustained: true,
            risk_flags: vec![],
            default_policy: "allow".into(),
        },
        handler,
    );
}

#[test]
fn failed_full_sync_retains_settlements_and_acknowledged_revision() {
    let fail = Arc::new(AtomicBool::new(false));
    let fail_copy = Arc::clone(&fail);
    let posts = Arc::new(Mutex::new(Vec::new()));
    let post_copy = Arc::clone(&posts);
    let sdk = sdk(Box::new(move |_, payload| {
        if fail_copy.load(Ordering::SeqCst) {
            return Err("unavailable".into());
        }
        post_copy.lock().unwrap().push(payload.clone());
        Ok(())
    }));
    register(
        &sdk,
        Box::new(|_, _, _| EffectOutcome::StartedExecuting(Box::new(|| {}))),
    );
    sdk.publish_capabilities_and_baseline(SlotPublishOptions::default())
        .unwrap();
    sdk.handle_origin_execute(&request("one")).unwrap();
    fail.store(true, Ordering::SeqCst);
    sdk.complete_step("one", true, None, None);
    assert!(sdk.flush_full_sync().is_err());
    assert_eq!(sdk.current_rev(), 1);
    assert_eq!(sdk.metrics().frames_synced, 1);
    assert_eq!(sdk.state.lock().unwrap().pending_settled.len(), 1);
    fail.store(false, Ordering::SeqCst);
    sdk.flush_full_sync().unwrap();
    assert_eq!(sdk.current_rev(), 2);
    assert!(sdk.state.lock().unwrap().pending_settled.is_empty());
    assert!(canonicalize_utf8(posts.lock().unwrap().last().unwrap())
        .unwrap()
        .contains("\"one\""));
}

#[test]
fn publication_failure_does_not_publish_baseline_or_report_success() {
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_copy = Arc::clone(&calls);
    let sdk = sdk(Box::new(move |_, _| {
        calls_copy.fetch_add(1, Ordering::SeqCst);
        Err("rejected".into())
    }));
    assert_eq!(
        sdk.publish_capabilities_and_baseline(SlotPublishOptions::default()),
        Err("rejected".into())
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(sdk.current_rev(), 0);
}

#[test]
fn sync_gate_fences_concurrent_flush_and_epoch_advance() {
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Mutex::new(release_rx);
    let sdk = sdk(Box::new(move |_, _| {
        entered_tx.send(()).unwrap();
        release_rx
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(3))
            .unwrap();
        Err("failed first send".into())
    }));
    let worker_sdk = Arc::clone(&sdk);
    let worker = std::thread::spawn(move || worker_sdk.flush_full_sync());
    entered_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    assert_eq!(sdk.flush_dirty_sync(false), Err("sync_busy".into()));
    assert_eq!(sdk.advance_epoch(), Err("sync_busy".into()));
    release_tx.send(()).unwrap();
    assert!(worker.join().unwrap().is_err());
    assert_eq!((sdk.current_epoch(), sdk.current_rev()), (1, 0));
}

#[test]
fn execute_reentrant_completion_and_duplicate_do_not_deadlock_or_repeat_effects() {
    let sdk = sdk(Box::new(|_, _| Ok(())));
    let weak = Arc::downgrade(&sdk);
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_copy = Arc::clone(&calls);
    register(
        &sdk,
        Box::new(move |_, _, id| {
            calls_copy.fetch_add(1, Ordering::SeqCst);
            let sdk = weak.upgrade().unwrap();
            assert_eq!(sdk.current_epoch(), 1);
            assert_eq!(
                sdk.handle_origin_execute(&request(id)).unwrap().state,
                "executing"
            );
            sdk.complete_step(id, true, None, None);
            EffectOutcome::StartedExecuting(Box::new(|| {
                panic!("completed step must not be cancelled")
            }))
        }),
    );
    assert_eq!(
        sdk.handle_origin_execute(&request("reentrant"))
            .unwrap()
            .state,
        "succeeded"
    );
    assert_eq!(
        sdk.handle_origin_execute(&request("reentrant"))
            .unwrap()
            .state,
        "succeeded"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let mut changed = request("reentrant");
    changed.args.insert("changed".into(), JsonValue::Bool(true));
    assert_eq!(
        sdk.handle_origin_execute(&changed).unwrap_err().code,
        "conflict"
    );
}

#[test]
fn execute_rejects_wrong_slot_epoch_kind_and_chat_is_deduplicated() {
    let calls = Arc::new(AtomicUsize::new(0));
    let copy = Arc::clone(&calls);
    let sdk = OriginSdk::new(
        "slot",
        "companion",
        "player_metered",
        "",
        "",
        Box::new(|_, _| {}),
    )
    .with_chat_handler(move |_, _| {
        copy.fetch_add(1, Ordering::SeqCst);
    });
    let mut req = request("chat");
    req.kind = "deliver_chat".into();
    req.method_id = None;
    req.actor = None;
    req.args
        .insert("audience".into(), JsonValue::from("player_only"));
    req.args.insert("text".into(), JsonValue::from("hello"));
    req.args
        .insert("ai_provenance".into(), JsonValue::Bool(true));
    req.slot_id = "other".into();
    assert_eq!(
        sdk.handle_origin_execute(&req).unwrap_err().code,
        "not_found"
    );
    req.slot_id = "slot".into();
    req.epoch = 2;
    assert_eq!(
        sdk.handle_origin_execute(&req).unwrap_err().code,
        "stale_context"
    );
    req.epoch = 1;
    req.kind = "unknown".into();
    assert_eq!(
        sdk.handle_origin_execute(&req).unwrap_err().code,
        "invalid_arguments"
    );
    req.kind = "deliver_chat".into();
    sdk.handle_origin_execute(&req).unwrap();
    sdk.handle_origin_execute(&req).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn execute_parser_rejects_defaulted_and_malformed_fields() {
    for raw in [
        r#"{"slot_id":"slot","execution_id":"id","kind":"invoke","args":{}}"#,
        r#"{"slot_id":"slot","epoch":1,"execution_id":"id","args":{}}"#,
        r#"{"slot_id":"slot","epoch":1,"kind":"cancel","execution_id":"id","args":[]}"#,
        r#"{"slot_id":"slot","epoch":1,"kind":"cancel","execution_id":"id","method_id":9,"args":{}}"#,
    ] {
        let value = jcs::parse_strict_json(raw).unwrap();
        assert!(OriginExecuteRequest::from_json(value.as_object().unwrap()).is_err());
    }
}

#[test]
fn cancellation_before_invocation_fences_late_delivery() {
    let sdk = sdk(Box::new(|_, _| Ok(())));
    register(
        &sdk,
        Box::new(|_, _, _| panic!("cancelled execution must not start")),
    );
    assert_eq!(sdk.cancel_in_flight_step("late").state, "cancelled");
    assert_eq!(
        sdk.handle_origin_execute(&request("late")).unwrap().state,
        "cancelled"
    );
}

#[test]
fn stale_epoch_cancellation_cannot_create_current_epoch_tombstone() {
    let sdk = sdk(Box::new(|_, _| Ok(())));
    register(
        &sdk,
        Box::new(|_, _, _| EffectOutcome::ImmediateSucceeded(JsonObject::new())),
    );
    sdk.advance_epoch().unwrap();
    let mut cancel = request("current");
    cancel.kind = "cancel".into();
    cancel.method_id = None;
    cancel.actor = None;
    assert_eq!(
        sdk.handle_origin_execute(&cancel).unwrap_err().code,
        "stale_context"
    );
    // The mutation helper also checks after the outer admission lock is released.
    assert_eq!(
        sdk.cancel_in_flight_step_at_epoch("current", Some(1))
            .unwrap_err()
            .code,
        "stale_context"
    );
    assert!(!sdk.state.lock().unwrap().ledger.contains_key("current"));
    let mut invoke = request("current");
    invoke.epoch = 2;
    assert_eq!(
        sdk.handle_origin_execute(&invoke).unwrap().state,
        "succeeded"
    );
}

#[test]
fn jcs_binary64_boundaries_and_unicode_roundtrip() {
    for (input, expected) in [
        ("9007199254740993", "9007199254740992"),
        ("9223372036854775807", "9223372036854776000"),
        ("-0.0", "0"),
        ("1e-6", "0.000001"),
        ("1e-7", "1e-7"),
        ("1e21", "1e+21"),
        ("1e20", "100000000000000000000"),
        ("333333333.33333329", "333333333.3333333"),
        ("5e-324", "5e-324"),
    ] {
        let value = jcs::parse_strict_json(input).unwrap();
        assert_eq!(canonicalize_utf8(&value).unwrap(), expected, "{input}");
    }
    assert_eq!(JsonValue::Float(9223372036854775808.0).as_i64(), None);
    let text = "你好😀".repeat(2048);
    assert_eq!(
        jcs::parse_strict_json(&format!("\"{text}\"")).unwrap(),
        JsonValue::Str(text)
    );
}
