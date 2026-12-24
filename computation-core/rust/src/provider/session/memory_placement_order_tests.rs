use super::*;

fn opening(n: usize) -> (serde_json::Value, Vec<String>) {
    let (mut current, mut rows) = board(n);
    current["rev"] = json!(n + 1);
    current["state_brief"]["map"]["flips_count"] = json!(n);
    for (i, row) in rows.iter_mut().enumerate() {
        *row = row.replace(&format!("\"rev\":{}", i + 1), &format!("\"rev\":{}", i + 2));
    }
    (current, rows)
}

const FIRST: &str = "第一张翻完又盖住的是啥？";

#[test]
fn memory_placements_opening_preserves_order_not_number_or_last_occurrence() {
    let (current, mut rows) = opening(41);
    // Start with #2 instead of #1. Repeated sightings are not new identities.
    for (i, row) in rows[..40].iter_mut().enumerate() {
        *row = tile(i + 2, 2 - i % 2).replace("\"row\":1", "\"row\":1,\"state\":\"revealed\"");
    }
    for (q, n) in [
        (FIRST, 1),
        ("最先翻开的是什么？", 1),
        ("What was the first card flipped?", 1),
        ("第二张翻开的是什么？", 2),
        ("开局前两张翻开的是什么？", 2),
    ] {
        assert_eq!(
            focused_placements(&rows, q, &current, 1).unwrap(),
            rows[..n],
            "{q}"
        );
    }
}

#[test]
fn memory_placements_opening_refuses_incomplete_or_conflicting_histories() {
    let (current, rows) = opening(41);
    let focus = |r: &[String], c: &serde_json::Value| focused_placements(r, FIRST, c, 1);
    assert!(focus(&rows[1..], &current).is_none());
    assert!(focus(&rows[..40], &current).is_none());
    for count in [json!(null), json!("41"), json!(40), json!(42)] {
        let mut changed = current.clone();
        changed["state_brief"]["map"]["flips_count"] = count;
        assert!(focus(&rows, &changed).is_none());
    }
    let mut changed = rows.clone();
    changed[0] = changed[0].replace("\"rev\":2", "\"rev\":1");
    assert!(focus(&changed, &current).is_none());
    changed[0] = rows[0].clone();
    changed[20] = changed[20].replace("pine", "oak");
    assert!(focus(&changed, &current).is_none());
    let mut changed = rows.clone();
    changed[0] = rows.last().unwrap().replace("\"rev\":42", "\"rev\":2");
    assert!(focus(&changed, &current).is_none());
    for q in [
        "先翻第一张",
        "第一张翻完又盖住的是啥？再翻开它",
        "松树是第几次翻开的？",
        "第一张被盖住的牌是什么？",
        "最后翻开的是什么？",
    ] {
        assert!(focused_placements(&rows, q, &current, 1).is_none(), "{q}");
    }
}

const UNSEEN: &str = "只根据见过的牌，哪张是云朵？";

#[test]
fn memory_placements_unseen_keeps_last_original_of_every_identity() {
    let (current, rows) = opening(41);
    for q in [
        UNSEEN,
        "只按已经见过的牌，哪张是云朵图案？不要翻牌，只答编号数字或未知。",
        "只看见过的牌，哪一张是河流？",
        "只根据见过的牌，哪张是松树？",
    ] {
        assert_eq!(
            focused_placements(&rows, q, &current, 1).unwrap(),
            rows[38..],
            "{q}"
        );
    }
    for q in [
        "哪张是云朵？",
        "只根据见过的牌，哪张是河流或云朵？",
        "只根据见过的牌，哪张是最先翻开的？",
        "只根据见过的牌，哪张是第二次？",
        "只根据见过的牌，哪张是出现两遍？",
        "只按见过的牌，哪张是云朵？翻开它。",
        "只看见过的牌，哪张是云朵再翻开？",
    ] {
        assert!(focused_placements(&rows, q, &current, 1).is_none(), "{q}");
    }
}

#[test]
fn memory_placements_unseen_preserves_old_one_off_sightings_without_truncation() {
    let (mut current, mut rows) = opening(41);
    for id in 4..=9 {
        current["state_brief"]["map"]["tiles"]
            .as_array_mut()
            .unwrap()
            .push(json!({"tile_number":id,"row":1,"col":id,"state":"hidden"}));
        let i = id - 4;
        rows[i] = tile(i + 2, id).replace("\"row\":1", "\"row\":1,\"state\":\"revealed\"");
        let focus = focused_placements(&rows, UNSEEN, &current, 1);
        if id == 9 {
            assert!(
                focus.is_none(),
                "must not drop an identity to fit eight rows"
            );
        } else {
            assert_eq!(focus.unwrap(), [&rows[..=i], &rows[38..]].concat());
        }
    }
}

#[test]
fn memory_placements_unseen_requires_complete_stable_board() {
    let (mut current, mut rows) = opening(41);
    let focus =
        |rows: &[String], current: &serde_json::Value| focused_placements(rows, UNSEEN, current, 1);
    assert!(focus(&rows[1..], &current).is_none());
    current["state_brief"]["map"]["flips_count"] = json!(40);
    assert!(focus(&rows[1..], &current).is_none());
    current["state_brief"]["map"]["flips_count"] = json!(41);
    current["rev"] = json!(43);
    assert!(focus(&rows, &current).is_none());
    current["rev"] = json!(42);
    rows[12] = rows[12].replace("pine", "oak");
    assert!(focus(&rows, &current).is_none());
}

fn exercise_history(query: &str, benchmark: Option<&'static str>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let (current, history) = opening(192);
    for row in &history {
        service
            .store
            .append_memory_with_id(&ns, "tenant", "player", "slot", 1, "", "passive", row)
            .unwrap()
            .unwrap();
    }
    {
        let mut s = session.lock().unwrap();
        s.memory_epoch = 1;
        s.last_known_epoch = 1;
        s.last_known_rev = 193;
        s.epoch_observation_count = 192;
        s.epoch_observations = history[172..]
            .iter()
            .map(|v| serde_json::from_str(v).unwrap())
            .collect();
    }
    let compose = || {
        service.compose_epoch_memories(
            &session,
            &ns,
            1,
            &current,
            &[],
            &Default::default(),
            Some(query),
        )
    };
    let result = compose();
    if let Some(name) = benchmark {
        eprintln!(
            "{name} records={} first={}",
            result.len(),
            result.contains(&history[0])
        );
        crate::provider::perf::measure(name, 80, || {
            std::hint::black_box(compose());
        });
        return;
    }
    let expected = if query == FIRST {
        &history[..1]
    } else {
        &history[189..]
    };
    assert_eq!(result, expected);
    session.lock().unwrap().epoch_observation_count += 1;
    assert_eq!(compose().len(), 24);
}

#[test]
fn memory_placements_opening_checks_session_coverage() {
    exercise_history(FIRST, None);
}

#[test]
fn memory_placements_unseen_checks_session_coverage() {
    exercise_history(UNSEEN, None);
}

#[test]
#[ignore = "manual release benchmark including storage and prompt assembly"]
fn perf_memory_opening_composition_192() {
    exercise_history(FIRST, Some("memory-opening-192"));
}

#[test]
#[ignore = "manual release benchmark including storage and prompt assembly"]
fn perf_memory_unseen_composition_192() {
    exercise_history(UNSEEN, Some("memory-unseen-192"));
}
