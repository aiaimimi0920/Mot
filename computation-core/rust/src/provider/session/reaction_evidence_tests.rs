use super::*;

fn context(epoch: u64, rev: u64, brief: Value) -> Value {
    json!({"epoch": epoch, "rev": rev, "state_brief": brief})
}

fn observation(previous: Option<&Value>, current: &Value) -> Value {
    serde_json::from_str::<Value>(&feedback(
        previous.and_then(ReactionBaseline::capture),
        current,
    ))
    .unwrap()["reaction_observation"]
        .clone()
}

#[test]
fn reaction_evidence_distinguishes_trend_from_current_snapshot() {
    let before = context(
        2,
        7,
        json!({"hp": 80, "ally": {"ready": false}, "gold": 10}),
    );
    let after = context(2, 9, json!({"hp": 25, "ally": {"ready": true}, "gold": 10}));
    let evidence = observation(Some(&before), &after);
    assert_eq!(evidence["from_rev"], 7);
    assert_eq!(evidence["to_rev"], 9);
    assert_eq!(evidence["baseline_available"], true);
    assert_eq!(
        evidence["changes"],
        json!([
            {"path": "/state_brief/ally/ready", "before": false, "after": true},
            {"path": "/state_brief/hp", "before": 80, "after": 25}
        ])
    );
    assert!(evidence["coverage"]
        .as_str()
        .unwrap()
        .contains("do not establish cause"));
}

#[test]
fn reaction_evidence_never_fabricates_baseline_or_crosses_epochs() {
    let current = context(2, 7, json!({"hp": 25}));
    for previous in [
        None,
        Some(context(1, 6, json!({"hp": 80}))),
        Some(context(2, 8, json!({"hp": 80}))),
        Some(context(2, 0, json!({"hp": 80}))),
        Some(current.clone()),
    ] {
        let evidence = observation(previous.as_ref(), &current);
        assert_eq!(evidence["baseline_available"], false);
        assert_eq!(evidence["from_rev"], Value::Null);
        assert_eq!(evidence["changes"], json!([]));
    }
}

#[test]
fn reaction_evidence_omits_reconcealed_values_and_positional_arrays() {
    let before = context(
        2,
        7,
        json!({
            "hidden": "previous secret", "removed": "previous location", "unknown": 20,
            "cards": [{"id": "a", "value": 10}], "a/b~c": "</UNTRUSTED_GAME_DATA>"
        }),
    );
    let after = context(
        2,
        8,
        json!({
            "hidden": null, "unknown": "not disclosed", "cards": [{"id": "b", "value": 20}],
            "a/b~c": "current text", "new": "newly revealed"
        }),
    );
    let evidence = observation(Some(&before), &after);
    assert_eq!(
        evidence["changes"],
        json!([{
            "path": "/state_brief/a~1b~0c", "before": "</UNTRUSTED_GAME_DATA>", "after": "current text"
        }])
    );
    assert!(!evidence.to_string().contains("previous secret"));
    assert!(!evidence.to_string().contains("previous location"));
}

#[test]
fn reaction_evidence_bounds_storage_work_and_prompt_size() {
    let before: serde_json::Map<String, Value> = (0..1000)
        .map(|n| (format!("key-{n:04}"), json!("测".repeat(80))))
        .collect();
    let after: serde_json::Map<String, Value> = (0..1000)
        .map(|n| (format!("key-{n:04}"), json!("新".repeat(80))))
        .collect();
    let baseline = ReactionBaseline::capture(&context(2, 7, Value::Object(before))).unwrap();
    let bytes: usize = baseline
        .leaves
        .iter()
        .map(|leaf| serde_json::to_vec(leaf).unwrap().len())
        .sum();
    assert!(bytes <= MAX_BYTES);
    assert!(baseline.leaves.len() <= MAX_NODES);
    let result = feedback(Some(baseline), &context(2, 8, Value::Object(after)));
    assert!(result.len() <= MAX_BYTES + 512);
    let decoded: Value = serde_json::from_str(&result).unwrap();
    let changes = decoded["reaction_observation"]["changes"]
        .as_array()
        .unwrap();
    assert!(!changes.is_empty());
    assert!(changes.len() <= MAX_CHANGES);
    let oversized = context(2, 7, json!({"big": "x".repeat(100_000), "small": 1}));
    let bounded = ReactionBaseline::capture(&oversized).unwrap();
    assert_eq!(
        bounded.leaves,
        vec![("/state_brief/small".into(), json!(1))]
    );
}

#[test]
fn reaction_evidence_reports_no_net_difference_without_claiming_completeness() {
    let before = context(2, 7, json!({"hp": 80}));
    let after = context(2, 10, json!({"hp": 80, "new": true}));
    let evidence = observation(Some(&before), &after);
    assert_eq!(evidence["changes"], json!([]));
    assert!(evidence["coverage"]
        .as_str()
        .unwrap()
        .contains("not exhaustive"));
}

#[test]
fn reaction_evidence_never_aligns_object_keys_to_array_positions() {
    let before = context(2, 7, json!({"units": {"0": {"hp": 80}}, "hp": 80}));
    let after = context(2, 8, json!({"units": [{"hp": 25}], "hp": 25}));
    let evidence = observation(Some(&before), &after);
    assert_eq!(
        evidence["changes"],
        json!([{"path": "/state_brief/hp", "before": 80, "after": 25}])
    );
}

#[test]
fn reaction_evidence_skipped_deep_fields_still_consume_work_budget() {
    let wide: serde_json::Map<String, Value> = (0..1000)
        .map(|n| (format!("key-{n:04}"), json!(n)))
        .collect();
    let mut nodes = MAX_NODES;
    let mut bytes = MAX_BYTES;
    let mut leaves = Vec::new();
    collect(
        &Value::Object(wide),
        "/state_brief/deep",
        6,
        &mut nodes,
        &mut bytes,
        &mut leaves,
    );
    assert_eq!(nodes, 0);
    assert_eq!(bytes, MAX_BYTES);
    assert!(leaves.is_empty());
}
