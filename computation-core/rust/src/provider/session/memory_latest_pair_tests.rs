use super::*;

#[path = "memory_endpoint_tests.rs"]
mod endpoints;

#[path = "memory_recent_pair_tests.rs"]
mod recent_pair;

#[path = "memory_trend_tests.rs"]
mod trend;

const NUMBER: &str = "二号和一号的最新读数分别是多少？";
const POSITION: &str = "左边和中间最后一次看到的读数各是多少？";
const CONFLICT: &str = "左边和一号的最新读数分别是多少？";

fn changing(board: &Value) -> Vec<String> {
    (0..192)
        .map(|i| {
            // Gauge 1 disappears from the recent window. Gauge 2 changes
            // repeatedly, and the very last observation is a distractor.
            let index = if i < 9 { i % 3 } else { 1 + i % 2 };
            let mut gauge = board["state_brief"]["lab"]["gauges"][index].clone();
            gauge["reading"] = json!(index * 100 + i % 13);
            json!({"rev":i+2,"timeline":"lab","seen":{"lab":{"gauges":[gauge]}}}).to_string()
        })
        .collect()
}

fn exercise_latest(benchmark: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let board = panel();
    let rows = changing(&board);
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
    let compose = |q: &str| {
        service.compose_epoch_memories(&session, &ns, 2, &board, &[], &Default::default(), Some(q))
    };
    for (name, q) in [
        ("memory-latest-number-192", NUMBER),
        ("memory-latest-position-192", POSITION),
        ("memory-latest-conflict-192", CONFLICT),
    ] {
        let prompt = compose(q);
        if benchmark {
            eprintln!(
                "{name} records={} first_target={} second_target={}",
                prompt.len(),
                prompt.contains(&rows[6]),
                prompt.contains(&rows[190])
            );
            crate::provider::perf::measure(name, 80, || {
                std::hint::black_box(compose(q));
            });
        } else if q == CONFLICT {
            assert_eq!(prompt.len(), 24);
        } else {
            assert_eq!(prompt.len(), 2, "{q}");
            assert_eq!(prompt, [rows[6].clone(), rows[190].clone()]);
            let (_, note) = crate::provider::llm::short_prompt_snapshot(&prompt, q, &board);
            assert!(note.contains("latest direct observation") && note.contains("requested order"));
        }
    }
    if !benchmark {
        let pending = json!({"rev":1,"timeline":"lab","seen":{"lab":{"gauges":[{"gauge_number":1,"label":"1号仪表","position":"left","reading":88}]}}});
        session
            .lock()
            .unwrap()
            .epoch_observations
            .push_back(pending.clone());
        assert!(compose(NUMBER).contains(&pending.to_string()));
    }
}

#[test]
fn memory_latest_pair_preserves_each_endpoint_in_history_order() {
    exercise_latest(false);
}

#[test]
fn memory_latest_pair_requires_independent_stable_complete_values() {
    let board = panel();
    let rows = changing(&board);
    let focus =
        |rows: &[String], q, ctx| super::super::focused_number(rows, q, ctx, 2).map(|f| f.rows);
    for (q, indices) in [
        ("两侧的最新读数分别多少？", [6, 191]),
        ("中间和左边最新读数各多少？", [6, 190]),
        ("三号和二号的最后一次读数分别是多少？", [190, 191]),
        (
            "右侧的仪表与２号仪表最近一次的读数各多少？只答数字。",
            [190, 191],
        ),
        ("一号和二号最后看到的读数分别是多少？", [6, 190]),
    ] {
        assert_eq!(
            focus(&rows, q, &board).unwrap(),
            indices.map(|i| rows[i].clone()),
            "{q}"
        );
    }
    for q in [
        CONFLICT,
        "一号和四号的最新读数分别是多少？",
        "一号阀门和二号的最新读数分别是多少？",
        "一号和二号最早的读数分别是多少？",
        "一号和二号最后两次的读数分别是多少？",
        "一号和二号的最新读数分别是多少？再打开一号",
        "一号和二号的最新读数相差多少？",
        "一号和二号和三号的最新读数分别是多少？",
        "一号和二号谁先显示了最新读数？",
    ] {
        assert!(focus(&rows, q, &board).is_none(), "{q}");
    }
    assert!(focus(&rows[9..], NUMBER, &board).is_none());
    let mut ambiguous = board.clone();
    ambiguous["state_brief"]["lab"]["gauges"][2]["position"] = json!("left");
    assert!(focus(&rows, POSITION, &ambiguous).is_none());
    for (path, value) in [
        ("/timeline", json!("other")),
        ("/rev", json!(3)),
        ("/seen/lab/gauges/0/reading", Value::Null),
        ("/seen/lab/gauges/0/reading", json!("unknown")),
        ("/seen/lab/gauges/0/position", json!("right")),
        ("/seen/lab/gauges/0/label", json!("2号阀门")),
    ] {
        let mut mixed = rows.clone();
        let mut obs: Value = serde_json::from_str(&mixed[190]).unwrap();
        *obs.pointer_mut(path).unwrap() = value;
        mixed[190] = obs.to_string();
        assert!(focus(&mixed, NUMBER, &board).is_none(), "{path}");
    }
    let mut partial = rows.clone();
    partial[190] = partial[190].replace("reading", "pressure");
    assert!(focus(&partial, NUMBER, &board).is_none());
}

#[test]
#[ignore = "manual release benchmark with a rare target and interleaved changes"]
fn perf_memory_latest_pair_192() {
    exercise_latest(true);
}
