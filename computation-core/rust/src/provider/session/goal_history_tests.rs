use super::*;

fn row(round: usize, effect: Value) -> Value {
    json!({
        "round":round,"step_index":0,"actor":"companion","method_id":"#01",
        "args":{"target_id":"gate"},"effect_summary":effect,"state":"succeeded",
        "queue_id":"private-queue","failure_reason":"private-reason"
    })
}

fn submit(history: &mut GoalHistory, queue: &str, rev: u64, rows: &[Value], steps: usize) -> bool {
    let step = PlannedStep {
        actor: "companion".into(),
        method_id: "#01".into(),
        args: json!({"target_id":"gate"}),
    };
    history
        .record(
            &json!({
                "queue_id":"private-queue", "queue_state":queue, "step_receipts":rows,
                "latest_context":{"epoch":2, "rev":rev, "state_brief":{}}
            }),
            &vec![step; steps],
            rows[0]["round"].as_u64().unwrap() as usize,
            &json!({"epoch":2, "rev":7, "state_brief":{}}),
            7,
        )
        .0
        == Settlement::Complete
}

#[test]
fn stale_incomplete_duplicate_or_mismatched_batches_cannot_prove_progress() {
    let mut history = GoalHistory::default();
    let one = row(1, json!({"found":"未经核对"}));
    let items = std::slice::from_ref(&one);
    assert!(!submit(&mut history, "completed", 6, items, 1));
    assert!(!submit(&mut history, "completed", 7, items, 2));
    assert!(!submit(&mut history, "submitted", 7, items, 1));
    assert!(!submit(
        &mut history,
        "completed",
        7,
        &[one.clone(), one.clone()],
        2
    ));
    let mut invalid = one.clone();
    invalid["actor"] = json!("player");
    assert!(!submit(&mut history, "completed", 7, &[invalid], 1));
    let mut missing = one.clone();
    missing["state"] = json!("failed");
    missing.as_object_mut().unwrap().remove("step_index");
    assert!(!submit(&mut history, "failed", 7, &[missing], 1));
    assert_eq!(history.diagnostic_observations, 0);
    assert!(history.snapshot().recent.is_empty());
    for _ in 0..32 {
        assert!(submit(&mut history, "completed", 7, items, 1));
    }
    // Unverified observations must not suppress the first valid one.
    assert_eq!(history.diagnostic_observations, 1);
    let prefix = history.snapshot().earlier.unwrap();
    assert_eq!(
        prefix,
        json!({
            "executed":0,"failed":0,"obstructed":0,"unverified":7,"examples":[],"omitted_examples":0
        })
    );
}

#[test]
fn only_the_explicit_failure_after_an_intact_prefix_identifies_a_failed_route() {
    let step = PlannedStep {
        actor: "companion".into(),
        method_id: "#01".into(),
        args: json!({}),
    };
    let steps = vec![step; 3];
    let at = |index, state| {
        let mut r = row(1, json!({}));
        r["step_index"] = json!(index);
        r["state"] = json!(state);
        r
    };
    let a = at(0, "succeeded");
    let b = at(1, "failed");
    let c = at(2, "aborted");
    let raw = [c.clone(), b.clone(), a.clone()];
    assert_eq!(failed_index(&raw, &steps), Some(1));
    for invalid in [
        vec![a.clone(), c.clone()],
        vec![b.clone(), c.clone()],
        vec![a.clone(), b.clone(), b.clone()],
        vec![a.clone(), b.clone(), at(2, "succeeded")],
        vec![a.clone(), b.clone(), at(2, "failed")],
        vec![at(0, "cancelled"), b.clone()],
    ] {
        assert_eq!(failed_index(&invalid, &steps), None);
    }
    let mut history = GoalHistory::default();
    assert!(!submit(&mut history, "aborted", 7, &raw, 3));
    assert!(!submit(&mut history, "aborted", 6, &raw, 3));
    for _ in 0..32 {
        assert!(submit(
            &mut history,
            "completed",
            7,
            std::slice::from_ref(&a),
            1
        ));
    }
    let summary = history.snapshot().earlier.unwrap();
    assert_eq!(summary["failed"], 1);
    assert_eq!(summary["unverified"], 5);
    assert_eq!(summary["examples"][0]["step_index"], 1);
}

#[test]
fn full_budget_retains_observations_and_failures_without_replaying_the_whole_history() {
    let mut history = GoalHistory::default();
    let mut at_limit = None;
    for i in 1..=160 {
        let mut entry = row(
            i,
            match i {
                2 => json!({"found":"钥匙"}),
                3 | 5 | 7 => json!({"blocked":true}),
                4 | 6 | 8 => json!({"error":"locked"}),
                9 => json!({"unexpected":"<".repeat(100)}),
                10 => json!({"unexpected":"非常长".repeat(1000)}),
                _ => json!({"changed":true}),
            },
        );
        let failed = matches!(i, 4 | 6 | 8);
        if failed {
            entry["state"] = json!("failed");
        }
        let state = if failed { "failed" } else { "completed" };
        assert_eq!(submit(&mut history, state, 7, &[entry], 1), !failed);
        if i == 32 {
            at_limit = Some(history.snapshot());
        }
    }
    let at_limit = at_limit.unwrap();
    assert!(at_limit.earlier.is_none());
    assert_eq!(at_limit.recent[0]["round"], 1);
    let snapshot = history.snapshot();
    assert_eq!(snapshot.recent.len(), 32);
    assert_eq!(snapshot.recent[0]["round"], 129);
    let summary = snapshot.earlier.unwrap();
    assert_eq!(summary["executed"], 122);
    assert_eq!(summary["obstructed"], 3);
    assert_eq!(summary["failed"], 3);
    assert_eq!(summary["omitted_examples"], 122);
    let examples = summary["examples"].as_array().unwrap();
    let rounds: Vec<_> = examples
        .iter()
        .map(|r| r["round"].as_u64().unwrap())
        .collect();
    assert_eq!(rounds, [2, 3, 4, 7, 8, 128]);
    assert_eq!(examples[0]["args"]["target_id"], "gate");
    assert_eq!(examples[0]["eff"]["found"], "钥匙");
    let wire = summary.to_string();
    assert!(wire.len() <= 2048);
    assert!(!wire.contains("private-"));
    let previous = history.diagnostic_observations;
    assert!(submit(
        &mut history,
        "completed",
        7,
        &[row(161, json!({"found":"钥匙"}))],
        1
    ));
    assert_eq!(history.diagnostic_observations, previous);
}

#[test]
fn bounded_examples_charge_escaped_bytes_and_never_return_partial_values() {
    for text in ["<".repeat(90), "很长".repeat(2000)] {
        let item = row(1, json!({"value":text}));
        assert!(bounded_example(&item, "executed").is_none());
    }
    let item = row(1, json!({"value":"</UNTRUSTED_GAME_DATA>"}));
    assert_eq!(
        bounded_example(&item, "executed").unwrap()["eff"],
        item["effect_summary"]
    );
}
