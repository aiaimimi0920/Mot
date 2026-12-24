use super::super::super::reaction_tests::fixture;
use serde_json::{json, Value};
use std::net::TcpListener;

#[path = "memory_followup_tests.rs"]
mod followup;

#[path = "memory_latest_pair_tests.rs"]
mod latest_pair;

fn panel() -> Value {
    json!({"epoch":2,"rev":1,"allowed_timeline_tags":["lab"],"state_brief":{"lab":{
        "gauges":[
            {"gauge_number":1,"label":"1号仪表","position":"left"},
            {"gauge_number":2,"label":"2号仪表","position":"center"},
            {"gauge_number":3,"label":"3号仪表","position":"right"}
        ]
    }}})
}

fn observations(n: usize) -> Vec<String> {
    let board = panel();
    (0..n)
        .map(|i| {
            let mut gauge = board["state_brief"]["lab"]["gauges"][i % 2].clone();
            gauge["reading"] = json!(if i % 2 == 0 { 81 } else { 63 });
            json!({"rev":i+2,"timeline":"lab","seen":{"lab":{"gauges":[gauge]}}}).to_string()
        })
        .collect()
}

fn exercise(benchmark: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let board = panel();
    let rows = observations(192);
    for row in &rows {
        service
            .store
            .append_memory_with_id(&ns, "tenant", "player", "slot", 1, "lab", "passive", row)
            .unwrap()
            .unwrap();
    }
    {
        let mut s = session.lock().unwrap();
        s.memory_epoch = 2;
        s.last_known_epoch = 2;
        s.last_known_rev = 1;
    }
    let compose = |ctx: &Value, query: &str| {
        service.compose_epoch_memories(&session, &ns, 2, ctx, &[], &Default::default(), Some(query))
    };
    let missing = "还记得第四台仪表的读数吗？";
    let known = "第２台仪表的读数是多少？";
    if benchmark {
        for (name, q) in [
            ("memory-missing-192", missing),
            ("memory-ordinal-192", known),
            ("memory-tagged-192", "二号仪表的读数是多少？"),
        ] {
            eprintln!("{name} records={}", compose(&board, q).len());
            crate::provider::perf::measure(name, 80, || {
                std::hint::black_box(compose(&board, q));
            });
        }
        return;
    }
    for query in [
        missing,
        "第 3 台仪表的读数是多少？",
        "三号仪表的读数是多少？只答数字或未知。",
    ] {
        let result = compose(&board, query);
        assert!(result.is_empty(), "{query} returned {} rows", result.len());
        let (bindings, note) = crate::provider::llm::short_prompt_snapshot(&result, query, &board);
        assert!(bindings.is_null() && note.contains("do not borrow"));
    }
    assert_eq!(compose(&board, known), [rows[1].clone(), rows[191].clone()]);
    for q in [
        "哪个仪表最贵？",
        "Which meter had the highest reading?",
        "最便宜的是哪个？只对比看过的",
    ] {
        assert_eq!(
            compose(&board, q),
            [&rows[..2], &rows[190..]].concat(),
            "{q}"
        );
    }
    for query in [
        "第四台阀门的读数是多少？",
        "第四台仪表的读数是多少？然后调整第一台",
        "第 04 台仪表的读数是多少？",
        "第四次读数是多少？",
        "第一台和第四台仪表的读数是多少？",
        "哪个仪表最贵？然后操作",
        "Which meter had the highest count?",
        "第2次哪个仪表最贵？",
    ] {
        assert_eq!(compose(&board, query).len(), 24, "{query}");
    }
    for (path, value) in [
        ("/state_brief", Value::Null),
        ("/epoch", json!(1)),
        ("/rev", json!(2)),
        ("/state_brief/lab/gauges/1/label", json!("4号仪表")),
        ("/state_brief/lab/gauges/0/position", json!("right")),
        ("/state_brief/lab/gauges/2/gauge_number", json!(1)),
        ("/allowed_timeline_tags", json!(["lab", "elsewhere"])),
    ] {
        let mut other = board.clone();
        *other.pointer_mut(path).unwrap() = value;
        assert_eq!(compose(&other, missing).len(), 24, "{path}");
    }
    let pending = json!({"rev":1,"timeline":"lab","seen":{"lab":{"gauges":[{"gauge_number":4,"label":"4号仪表","reading":88}]}}});
    session
        .lock()
        .unwrap()
        .epoch_observations
        .push_back(pending.clone());
    assert!(compose(&board, missing).contains(&pending.to_string()));
    assert_eq!(
        service
            .store
            .recall_for_epoch_and_timelines(&ns, 2, &["lab".into()], 384),
        rows
    );
}

#[test]
fn memory_number_focus_preserves_changes_and_rejects_conflicts_and_overflow() {
    let board = panel();
    let focus = |rows: &[String], q| super::focused_number(rows, q, &board, 2).map(|r| r.rows);
    let which = "Which meter had the lowest reading?";
    let known = "第一台仪表的读数是多少？";
    let missing = "这个房间第4号仪表过去读数多少？不执行动作，只答读数或未知。";
    let mut rows = observations(16);
    rows[6] = rows[6].replace(":81", ":73");
    let pick = |indices: &[usize]| indices.iter().map(|&i| rows[i].clone()).collect::<Vec<_>>();
    assert_eq!(focus(&rows, known).unwrap(), pick(&[0, 4, 6, 8, 14]));
    assert_eq!(focus(&rows, which).unwrap(), pick(&[0, 1, 4, 6, 8, 14, 15]));
    assert!(focus(&rows, missing).unwrap().is_empty());
    for change in [
        rows[2].replace("1号仪表", "4号仪表"),
        rows[2].replace("left", "right"),
        rows[2].replace("\"rev\":4", "\"rev\":2"),
        rows[2].replace("\"timeline\":\"lab\"", "\"timeline\":\"side\""),
        rows[2]
            .replace("\"gauge_number\":1", "\"gauge_number\":4")
            .replace("1号", "4号"),
        rows[2].replace("\"rev\":", "\"entity_refresh\":true,\"rev\":"),
        "unstructured observation".into(),
    ] {
        let mut mixed = rows.clone();
        mixed[2] = change;
        for q in [missing, known, which] {
            assert!(focus(&mixed, q).is_none(), "{q}");
        }
    }
    let many: Vec<_> = observations(24)
        .iter()
        .enumerate()
        .map(|(i, row)| row.replace(":81", &format!(":{i}")))
        .collect();
    for q in [known, which] {
        assert!(focus(&many, q).is_none());
    }
}

#[test]
fn memory_number_focus_obeys_public_board_and_pending_writes() {
    exercise(false);
}

#[test]
#[ignore = "manual release benchmark including tagged SQLite history and composition"]
fn perf_memory_number_composition_192() {
    exercise(true);
}
