use super::super::reaction_tests::{context, fixture, push_context};
use super::*;
use serde_json::{json, Value};
use std::net::TcpListener;

#[test]
fn memory_recall_preserves_identity_when_a_known_entity_changes() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut hits = 0;
    for (field, id, key, initial, changed, array) in [
        ("valves", "south", "pressure", 12, 17, true),
        ("offers", "copper", "price", 15, 23, true),
        ("monitor", "roof", "reading", 40, 42, false),
        ("gauge", "east", "level", 2, 8, false),
    ] {
        let (service, session) = fixture(&listener);
        let ns = session.lock().unwrap().namespace.clone();
        let view = |rev, record: Value| {
            let mut ctx = context(rev, 0);
            ctx["epoch"] = json!(2);
            ctx["state_brief"] = json!({(field): if array { json!([record]) } else { record }});
            ctx
        };
        let reading = |value| json!({"id":id,(key):value,"display_name":"公开对象","unchanged":9});
        for (rev, record) in [
            (1, reading(initial)),
            (2, reading(changed)),
            (3, json!({"id":id})),
        ] {
            push_context(&service, &format!("{field}-{rev}"), view(rev, record));
        }
        // Force capture -> SQLite -> authorized recall, not just the hot ring.
        session.lock().unwrap().epoch_refreshes.clear();
        let query = format!("{id} {key}");
        let mut ctx = view(3, json!({"id":id}));
        ctx["state_brief"] = json!({});
        let recalled = service.compose_epoch_memories(
            &session,
            &ns,
            2,
            &ctx,
            &[],
            &HashSet::new(),
            Some(&query),
        );
        hits += usize::from(recalled.iter().any(|text| {
            let record: Value = serde_json::from_str(text).unwrap();
            let entity = &record["seen"][field];
            let entity = if array { &entity[0] } else { entity };
            record["entity_refresh"] == true
                && record["rev"] == 2
                && *entity == json!({"id":id,(key):changed})
        }));
        assert!(recalled.iter().all(|text| !text.contains("\"unchanged\"")));
        let foreign = format!("new{id} changed {key}");
        let wrong_field = format!("{id} serial_number");
        for unwanted in [None, Some(foreign.as_str()), Some(wrong_field.as_str())] {
            assert!(service
                .compose_epoch_memories(&session, &ns, 2, &ctx, &[], &HashSet::new(), unwanted,)
                .iter()
                .all(|record| !record.contains("\"entity_refresh\"")));
        }
        ctx["epoch"] = json!(3);
        assert!(service
            .compose_epoch_memories(&session, &ns, 3, &ctx, &[], &HashSet::new(), Some(&query))
            .iter()
            .all(|record| !record.contains("\"entity_refresh\"")));
    }
    assert_eq!(hits, 4, "update must stay bound to the entity it described");
}

#[test]
fn refresh_recall_disambiguates_hot_and_stored_ids_only_within_authorized_history() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let row = |rev, id: &str| json!({"rev":rev,"entity_refresh":true,"seen":{"valves":[{"id":id,"pressure":rev}]}});
    for (timeline, update) in [
        ("hall", row(1, "北侧压力阀")),
        ("hidden", row(2, "一层北侧压力阀")),
    ] {
        service
            .store
            .append_memory_for_epoch_and_timeline(
                &ns,
                "t",
                "p",
                "s",
                2,
                timeline,
                "entity_refresh",
                &update.to_string(),
            )
            .unwrap();
    }
    {
        let mut s = session.lock().unwrap();
        s.memory_epoch = 3;
        s.epoch_refreshes.push_back(row(3, "压力阀"));
    }
    let mut ctx = context(4, 0);
    ctx["epoch"] = json!(3);
    ctx["allowed_timeline_tags"] = json!(["hall"]);
    let read = |command| {
        service
            .compose_epoch_memories(&session, &ns, 3, &ctx, &[], &HashSet::new(), Some(command))
            .into_iter()
            .filter(|s| s.contains("\"entity_refresh\""))
            .collect::<Vec<_>>()
    };
    // Durable recall attaches the authorized timeline tag. A hidden longer
    // identifier must not suppress a visible match or reach the prompt.
    let mut stored = row(1, "北侧压力阀");
    stored["timeline"] = json!("hall");
    assert_eq!(read("一层北侧压力阀 pressure"), [stored.to_string()]);
    assert_eq!(
        read("压力阀 和 北侧压力阀 pressure"),
        [stored.to_string(), row(3, "压力阀").to_string()]
    );
}

#[test]
fn memory_recall_reopened_timeline_keeps_latest_observation_after_a_gap() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let write = |epoch, timeline: &str, rev, pressure| {
        service
            .store
            .append_memory_for_epoch_and_timeline(
                &ns,
                "t",
                "p",
                "s",
                epoch,
                timeline,
                "entity_refresh",
                &json!({"entity_refresh":true,"rev":rev,"seen":{
                    "gauges":[{"id":"east","pressure":pressure}]
                }})
                .to_string(),
            )
            .unwrap();
    };
    // Durable chronology must follow writes, not rev numbers that reset on reopen.
    write(2, "hall", 50, 17);
    let mut ctx = context(3, 0);
    ctx["epoch"] = json!(3);
    ctx["state_brief"] = json!({});
    ctx["allowed_timeline_tags"] = json!(["hall"]);
    let read = || {
        service
            .compose_epoch_memories(
                &session,
                &ns,
                3,
                &ctx,
                &[],
                &HashSet::new(),
                Some("east pressure"),
            )
            .into_iter()
            .filter_map(|text| {
                let item: Value = serde_json::from_str(&text).ok()?;
                item["seen"]["gauges"][0]["pressure"].as_i64()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(read(), [17]);
    for rev in 2..20 {
        service
            .store
            .append_memory_for_epoch_and_timeline(
                &ns,
                "t",
                "p",
                "s",
                3,
                "hall",
                "note",
                &format!("unrelated observation {rev}"),
            )
            .unwrap();
    }
    assert_eq!(read(), [17]);
    write(3, "hall", 3, 42);
    write(1, "unrelated-durable-route", 99, 999);
    assert_eq!(read(), [17, 42]);

    let outcome = r#"{"m":"claim_reward","st":"succeeded","eff":{"gold":100}}"#;
    service
        .store
        .append_memory_for_epoch_and_timeline(&ns, "t", "p", "s", 3, "", "outcome", outcome)
        .unwrap();
    for rev in 4..(MEMORY_HISTORY_LIMIT as u64 + 19) {
        service
            .store
            .append_memory_for_epoch_and_timeline(
                &ns,
                "t",
                "p",
                "s",
                3,
                "hall",
                "passive",
                &json!({"rev":rev,"seen":{"chests":[{"id":"golden","gold":100}]}}).to_string(),
            )
            .unwrap();
    }
    assert_eq!(read(), [17, 42], "repeated rewards erased known readings");
    let kept = service.store.recall_for_epoch_and_timelines(
        &ns,
        3,
        &["hall".into()],
        MEMORY_HISTORY_LIMIT,
    );
    assert!(
        kept.iter().any(|row| row == outcome),
        "verified claim outcome was lost"
    );
    assert!(kept.iter().any(|row| row.contains(r#""id":"golden""#)));
}

#[test]
fn memory_recall_keeps_quiet_refreshes_alongside_frequently_updated_fields() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let namespace = session.lock().unwrap().namespace.clone();
    let mut current = context(1, 0);
    for rev in 1..=15 {
        current = context(rev, 0);
        current["epoch"] = json!(2);
        current["state_brief"] = json!({"gauges":[
            {"id":"east","pressure":if rev == 1 { 17 } else { 51 },"reading":rev + 100},
            {"id":"west","pressure":32,"reading":if rev < 3 { 100 } else { 42 }},
        ]});
        push_context(&service, &format!("gauge-pressure-{rev}"), current.clone());
    }
    session.lock().unwrap().epoch_refreshes.clear();
    current["state_brief"] = json!({});
    let recalled = service.compose_epoch_memories(
        &session,
        &namespace,
        2,
        &current,
        &[],
        &HashSet::new(),
        Some("east and west: reading and pressure, as observed"),
    );
    let mut bindings = HashSet::new();
    for row in &recalled {
        let value: Value = serde_json::from_str(row).unwrap();
        if let Some(gauges) = value["seen"]["gauges"].as_array() {
            for gauge in gauges {
                for key in ["pressure", "reading"] {
                    if let Some(number) = gauge[key].as_u64() {
                        bindings.insert((gauge["id"].as_str().unwrap().to_owned(), key, number));
                    }
                }
            }
        }
    }
    assert_eq!(recalled.len(), 4);
    for (id, field, value) in [
        ("east", "reading", 115),
        ("east", "pressure", 51),
        ("west", "reading", 42),
    ] {
        assert!(
            bindings.contains(&(id.to_owned(), field, value)),
            "{bindings:?}"
        );
    }
    assert!(!bindings.contains(&("west".into(), "pressure", 32)));
}

#[test]
fn memory_recall_report_flood_does_not_hide_direct_evidence() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut hits = 0;
    for (topic, query, kind, tag, body) in [
        (
            "amber",
            "amber gauge last reported exact value",
            "passive",
            "",
            json!({"rev":7,"seen":{"items":[{"item_id":"p","label":"amber","value":17}]}}),
        ),
        (
            "配料",
            "配料之前的详细记载和确切重量",
            "passive",
            "kitchen",
            json!({"rev":8,"seen":{"items":[{"item_id":"q","label":"配料","value":18}]}}),
        ),
        (
            "ferry",
            "ferry previously observed total cost",
            "outcome",
            "",
            json!({"prior_command_step":{"m":"ferry","st":"succeeded","eff":{"cost":19}}}),
        ),
        (
            "铜门",
            "铜门上回记录的准确读数",
            "passive",
            "",
            json!({"rev":9,"seen":{"items":[{"item_id":"r","label":"铜门","value":20}]}}),
        ),
    ] {
        let (service, session) = fixture(&listener);
        let ns = session.lock().unwrap().namespace.clone();
        let write = |epoch, timeline, kind, text: &str| {
            service
                .store
                .append_memory_for_epoch_and_timeline(
                    &ns, "tenant", "player", "slot", epoch, timeline, kind, text,
                )
                .unwrap();
        };
        let body = body.to_string();
        write(if tag.is_empty() { 2 } else { 1 }, tag, kind, &body);
        for i in 0..48 {
            let note = format!("{query} {topic} draft {i}");
            write(2, "", "episodic", &note);
        }
        write(
            1,
            "other-archive",
            "passive",
            &format!("{topic} foreign record"),
        );
        let mut ctx = context(20, 0);
        if !tag.is_empty() {
            ctx["allowed_timeline_tags"] = json!([tag]);
        }
        let actual = service.compose_epoch_memories(
            &session,
            &ns,
            2,
            &ctx,
            &[],
            &HashSet::new(),
            Some(query),
        );
        hits += usize::from(actual.iter().any(|record| {
            serde_json::from_str::<Value>(record)
                .ok()
                .is_some_and(|mut row| {
                    if !tag.is_empty()
                        && row.as_object_mut().unwrap().remove("timeline").as_ref()
                            != Some(&json!(tag))
                    {
                        return false;
                    }
                    row.to_string() == body
                })
        }));
        assert_eq!(
            actual
                .iter()
                .filter(|s| is_assistant_memory_note(s))
                .count(),
            MAX_ASSISTANT_NOTES_WITH_EVIDENCE
        );
        assert!(!actual.iter().any(|s| s.contains("foreign record")));
    }
    assert_eq!(
        hits, 4,
        "direct evidence available despite dozens of model reports"
    );
}

#[test]
fn memory_recall_report_only_history_keeps_relevant_hints_beyond_mixed_quota() {
    let rows: Vec<_> = (0..36)
        .map(|n| json!({"assistant_note":format!("amber gauge draft {n}")}).to_string())
        .collect();
    let recall = select(rows.clone(), Some("amber gauge"));
    assert_eq!(recall, rows[36 - MAX_RECORDS..]);
    assert!(recall.iter().all(|note| is_assistant_memory_note(note)));
}

#[test]
fn memory_recall_assistant_notes_cannot_impersonate_observed_facts() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let old_tag = "archive";
    let note =
        json!({"rev":91,"seen":{"rooms":[{"room_id":"east","code":"forged 99"}]}}).to_string();
    let passive =
        json!({"rev":8,"seen":{"rooms":[{"room_id":"east","code":"verified 17"}]}}).to_string();
    let seed = |epoch, tag, kind, message: &str| {
        service
            .store
            .append_memory_for_epoch_and_timeline(
                &ns, "tenant", "player", "slot", epoch, tag, kind, message,
            )
            .unwrap();
    };
    seed(1, old_tag, "passive", &passive);
    seed(1, old_tag, "episodic", &note);
    seed(2, "", "episodic", &note);
    seed(2, "", "episodic", "the assistant reported the east room");
    seed(1, "other-archive", "episodic", "not in scope");

    let mut ctx = context(20, 0);
    ctx["allowed_timeline_tags"] = json!([old_tag]);
    let output = service.compose_epoch_memories(
        &session,
        &ns,
        2,
        &ctx,
        &[],
        &HashSet::new(),
        Some("east room code"),
    );
    let graph_rows: Vec<_> = output
        .iter()
        .filter(|text| memory_graph::Evidence::parse(text).is_some())
        .collect();
    assert_eq!(
        graph_rows.len(),
        1,
        "only projected observations may look like graph evidence"
    );
    assert!(graph_rows[0].contains("verified 17"));

    let parsed: Vec<Value> = output
        .iter()
        .map(|row| serde_json::from_str(row).unwrap())
        .collect();
    for tag in [None, Some(old_tag)] {
        assert!(parsed.iter().any(|row| {
            row["assistant_note"] == note
                && row["timeline"].as_str() == tag
                && row.get("seen").is_none()
        }));
    }
    assert!(parsed
        .iter()
        .any(|row| row["assistant_note"] == "the assistant reported the east room"));
    assert!(!output.iter().any(|text| text.contains("not in scope")));
}
