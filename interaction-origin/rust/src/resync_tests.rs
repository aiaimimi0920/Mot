use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

// Script transport acknowledgements, never handler results. Record rejected
// attempts separately so they cannot count as delivered receipts.
fn exercise(errors: &[&'static str], explicit_full: bool) {
    let remaining = Arc::new(Mutex::new(VecDeque::from(errors.to_vec())));
    let sent = Arc::new(Mutex::new(Vec::new()));
    let calls = Arc::new(AtomicUsize::new(0));
    let sdk = OriginSdk::new_fallible("lab", "companion", "free", "", "", {
        let sent = sent.clone();
        let remaining = remaining.clone();
        Box::new(move |op, payload| {
            if op != "origin.sync" {
                return Ok(());
            }
            let mut frames = sent.lock().unwrap();
            let err = (!frames.is_empty())
                .then(|| remaining.lock().unwrap().pop_front())
                .flatten();
            frames.push((payload.as_object().unwrap().clone(), err));
            err.map_or(Ok(()), |e| Err(e.to_string()))
        })
    });
    sdk.bind_actor_subject("companion");
    sdk.register_capability(
        CapabilityEntry {
            method_id: "#01".into(),
            name: "hold".into(),
            description: "local test".into(),
            permitted_actors: vec!["companion".into()],
            params_schema: JsonObject::new(),
            sustained: true,
            risk_flags: vec![],
            default_policy: "allow".into(),
        },
        Box::new({
            let calls = calls.clone();
            move |_, _, _| {
                calls.fetch_add(1, Ordering::SeqCst);
                EffectOutcome::StartedExecuting(Box::new(|| {}))
            }
        }),
    );
    sdk.publish_capabilities_and_baseline(SlotPublishOptions::default())
        .unwrap();
    let req = OriginExecuteRequest {
        slot_id: "lab".into(),
        epoch: 1,
        kind: "invoke".into(),
        execution_id: "synthetic-hold".into(),
        method_id: Some("#01".into()),
        actor: Some("companion".into()),
        args: JsonObject::new(),
    };
    assert_eq!(sdk.handle_origin_execute(&req).unwrap().state, "executing");
    sdk.complete_step("synthetic-hold", true, None, None);
    assert_eq!(sdk.metrics().frames_rejected, errors.len() as u64);
    if errors.len() == 2 {
        let after_failure = sdk.current_rev();
        if explicit_full {
            sdk.flush_full_sync().unwrap();
            let frames = sent.lock().unwrap();
            let (last, err) = frames.last().unwrap();
            assert!(err.is_none());
            assert_eq!(
                last["settled_executions"].as_array().unwrap().len(),
                1,
                "successful recovery full omitted terminal receipt"
            );
        } else {
            assert_eq!(
                after_failure, 1,
                "failed full advanced acknowledged revision"
            );
            assert!(
                sdk.flush_dirty_sync(false).unwrap(),
                "normal next flush should recover"
            );
        }
        assert_eq!(after_failure, 1);
    }
    assert_eq!(sdk.handle_origin_execute(&req).unwrap().state, "succeeded");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(sdk.current_rev(), 2);
    let expected = OriginExecuteReply {
        execution_id: req.execution_id,
        state: "succeeded".into(),
        effect_summary: None,
        failure_reason: None,
    }
    .to_json();
    let frames = sent.lock().unwrap();
    assert_eq!(frames.len(), errors.len() + 2);
    for (i, (frame, err)) in frames.iter().skip(1).enumerate() {
        assert_eq!(*err, errors.get(i).copied());
        assert_eq!(
            frame["mode"].as_str(),
            Some(if i == 0 { "delta" } else { "full" })
        );
        assert_eq!(frame["rev"], JsonValue::from(2i64));
        assert_eq!(
            frame["settled_executions"],
            JsonValue::Array(vec![expected.clone()])
        );
    }
    drop(frames);
    assert_eq!(sdk.flush_dirty_sync(false), Ok(false));
    sdk.set_allowed_timeline_tags(vec!["fresh".into()], true)
        .unwrap();
    let frames = sent.lock().unwrap();
    let (fresh, err) = frames.last().unwrap();
    assert!(err.is_none());
    assert_eq!(fresh["mode"].as_str(), Some("delta"));
    assert_eq!(fresh["base_rev"], JsonValue::from(2i64));
    assert_eq!(fresh["settled_executions"], JsonValue::Array(vec![]));
}

#[test]
fn healthy_delta() {
    exercise(&[], false);
}
#[test]
fn stale_delta_then_full() {
    exercise(&["HTTP 409"], false);
}
#[test]
fn rejected_full_then_recovery() {
    exercise(&["HTTP 409", "HTTP 503"], false);
}
#[test]
fn rejected_full_then_explicit_full() {
    exercise(&["HTTP 409", "HTTP 503"], true);
}

#[test]
fn rejected_publication_keeps_acknowledged_view_and_returns_transport_error() {
    let up = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let sdk = OriginSdk::new_fallible("lab", "companion", "free", "", "", {
        let up = up.clone();
        Box::new(move |op, _| {
            if op == "origin.sync" && !up.load(Ordering::SeqCst) {
                Err("HTTP 503".into())
            } else {
                Ok(())
            }
        })
    });
    sdk.publish_capabilities_and_baseline(SlotPublishOptions::default())
        .unwrap();
    let basis = || {
        let s = sdk.state.lock().unwrap();
        (
            s.current_rev,
            s.last_brief_digest.clone(),
            s.last_sent_methods.clone(),
        )
    };
    let before = basis();
    sdk.bind_state_module(
        "lab",
        || JsonObject::from([("ticks".into(), 1i64.into())]),
        || {
            vec![ActiveMethodGrant {
                method_id: "#01".into(),
                actor: "companion".into(),
                readiness: "ready".into(),
                targets: vec![],
            }]
        },
    );
    up.store(false, Ordering::SeqCst);
    assert_eq!(sdk.flush_full_sync(), Err("HTTP 503".into()));
    assert_eq!(basis(), before);
    assert_eq!(sdk.flush_dirty_sync(false), Err("HTTP 503".into()));
    assert_eq!(basis(), before);
    up.store(true, Ordering::SeqCst);
    assert_eq!(sdk.flush_dirty_sync(false), Ok(true));
    let after = basis();
    assert_eq!(after.0, before.0 + 1);
    assert_ne!(after.1, before.1);
    assert_ne!(after.2, before.2);
}
