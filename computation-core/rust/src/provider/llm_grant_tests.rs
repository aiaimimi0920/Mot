use super::*;

fn grant(id: &str) -> Value {
    json!({"method_id":id,"actor":"companion","readiness":"ready",
        "targets":[{"target_id":"gate","readiness":"ready"}]})
}

fn initial(hint: &str, candidates: &[&str]) -> Result<Vec<PlannedStep>, String> {
    let mut grants: Vec<Value> = candidates.iter().map(|id| grant(id)).collect();
    grants.push(
        json!({"method_id":"#03","actor":"companion","readiness":"staged",
        "targets":[{"target_id":"gate","readiness":"staged","prerequisite_hint":hint}]}),
    );
    let caps = [
        json!({"method_id":"#01","name":"inspect"}),
        json!({"method_id":"#010","name":"inspect_lock"}),
        json!({"method_id":"#03"}),
    ];
    let scope =
        json!({"permitted_methods":{"#01":["companion"],"#010":["companion"],"#03":["companion"]}});
    let raw = json!([{"method_id":"#03","actor":"companion","args":{"target_id":"gate"}}]);
    sanitize_and_validate_steps(&raw, &caps, &scope, &json!({"active_methods":grants}), 4)
}

#[test]
fn prerequisite_uses_the_named_action_not_the_first_ready_grant() {
    for ids in [["#01", "#010"], ["#010", "#01"]] {
        for hint in [
            "requires_method:#010",
            "#010",
            "requires_method:inspect_lock",
            "Call inspect_lock first",
            "Call inspect_lock (#010) first",
            "先用#010再开门",
        ] {
            let steps = initial(hint, &ids).unwrap();
            assert_eq!(steps.len(), 2);
            assert_eq!(steps[0].method_id, "#010", "{hint}");
            assert_eq!(steps[0].args, json!({"target_id":"gate"}));
        }
    }
}

#[test]
fn missing_or_ambiguous_prerequisite_does_not_guess_a_ready_action() {
    for hint in [
        "#010",
        "#01_alt",
        "requires_method:#99",
        "requires_resource:timber",
        "requires_resource:#01",
        "requires_mana:3",
        "#",
        "Call inspect_lock (#01) first",
        "Do not call inspect first",
        "Do not call #01 first",
        "requires_method:inspect_lock",
    ] {
        assert!(initial(hint, &["#01"]).is_err(), "{hint}");
    }
    for hint in ["#01 or #010", "", "requires_proximity"] {
        assert!(initial(hint, &["#01", "#010"]).is_err(), "{hint}");
    }
    assert_eq!(
        initial("requires_proximity", &["#01"]).unwrap()[0].method_id,
        "#01"
    );
}

#[test]
fn prerequisite_requires_a_live_permitted_target_and_room_for_both_actions() {
    let staged = json!({"method_id":"#03", "actor":"companion","readiness":"staged",
        "targets":[{"target_id":"gate","readiness":"staged","prerequisite_hint":"#01"}]});
    let ctx = json!({"active_methods":[grant("#01"),staged]});
    let caps = [json!({"method_id":"#01"}), json!({"method_id":"#03"})];
    let scope = json!({"permitted_methods":{"#01":["companion"],"#03":["companion"]}});
    let raw = json!([["#03","companion",{"target_id":"gate"}]]);
    let validate = |ctx: &Value, scope: &Value, caps: &[Value], n| {
        sanitize_and_validate_steps(&raw, caps, scope, ctx, n)
    };
    assert_eq!(validate(&ctx, &scope, &caps, 2).unwrap().len(), 2);
    assert!(matches!(validate(&ctx,&scope,&caps,1), Err(e) if e == goal::NO_ACTIONS));
    let repeated = json!([["#03","companion",{"target_id":"gate"},2]]);
    assert!(
        matches!(sanitize_and_validate_steps(&repeated,&caps,&scope,&ctx,2), Err(e) if e == goal::NO_ACTIONS)
    );
    assert!(validate_followup_steps(&raw, &caps, &scope, &ctx, 2).is_err());
    for (path, value) in [
        ("/active_methods/0/actor", json!("player")),
        ("/active_methods/0/targets/0/target_id", json!("other")),
        ("/active_methods/0/targets/0/readiness", json!("staged")),
        ("/active_methods/1/targets/0/readiness", json!("expired")),
        (
            "/active_methods/1/targets/0/prerequisite_hint",
            json!(["#01"]),
        ),
    ] {
        let mut stale = ctx.clone();
        *stale.pointer_mut(path).unwrap() = value;
        assert!(validate(&stale, &scope, &caps, 2).is_err(), "{path}");
    }
    let mut denied = scope.clone();
    denied["permitted_methods"]["#01"] = json!(["player"]);
    assert!(validate(&ctx, &denied, &caps, 2).is_err());
    let mut extra = caps.clone();
    extra[0]["params_schema"] =
        json!({"type":"object","required":["tool"],"properties":{"tool":{"type":"string"}}});
    assert!(validate(&ctx, &scope, &extra, 2).is_err());
}

#[test]
#[ignore = "manual paired release benchmark"]
fn perf_first_queue_grants() {
    let raw = json!([["#01","companion",{"target_id":"gate"}]]);
    let caps = [json!({"method_id":"#01"})];
    let scope = json!({"permitted_methods":{"#01":["companion"]}});
    for n in [1, 128] {
        let mut grants: Vec<_> = (0..n - 1).map(|i| grant(&format!("#other{i}"))).collect();
        grants.push(grant("#01"));
        let context = json!({"active_methods":grants});
        let validate = || sanitize_and_validate_steps(&raw, &caps, &scope, &context, 4).unwrap();
        assert_eq!(validate()[0].method_id, "#01");
        crate::provider::perf::measure(&format!("validate-{n}"), 1000, || {
            std::hint::black_box(validate());
        });
    }
}
