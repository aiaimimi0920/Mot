use super::*;
use crate::provider::llm::short_prompt_data;
use crate::provider::memory_lookup_request::{endpoint_question, Span};
use crate::provider::session::memory_recall::focused_endpoints;
use crate::provider::session::{ProviderService, ProviderSession};
use std::sync::{Arc, Mutex};

#[path = "memory_compare_tests.rs"]
mod compare;
#[path = "memory_extrema_tests.rs"]
mod extrema;

const RETURN: &str = "本局一号仪表最近三次的读数回到原值了吗？";
const RISE: &str = "本局中间那个最近五次读数的变化趋势是什么？";
const FALL: &str = "这一局三号仪表的读数最近四次一直在下降吗？";
const MISSING: &str = "本局左边的仪表最近四次读数有什么变化？";

fn seed(
    service: &ProviderService,
    session: &Arc<Mutex<ProviderSession>>,
    tail: [i32; 10],
) -> (Value, Vec<String>) {
    let ns = session.lock().unwrap().namespace.clone();
    let mut board = panel();
    board["rev"] = json!(193);
    let mut rows = changing(&board);
    // Gauge 1 returns to zero after a rise. Gauges 2 and 3 alternate.
    rows[6] = rows[0].replacen(r#""rev":2"#, r#""rev":8"#, 1);
    for (row, value) in rows[182..].iter_mut().zip(tail) {
        let mut obs: Value = serde_json::from_str(row).unwrap();
        obs["seen"]["lab"]["gauges"][0]["reading"] = json!(value);
        *row = obs.to_string();
    }
    let write = |epoch, kind, row: &str| {
        service
            .store
            .append_memory_with_id(&ns, "tenant", "player", "slot", epoch, "lab", kind, row)
            .unwrap()
            .unwrap();
    };
    write(1, "passive", &rows[0]);
    for row in &rows {
        write(2, "passive", row);
    }
    write(2, "episodic", &rows[3]);
    {
        let mut s = session.lock().unwrap();
        s.memory_epoch = 2;
        s.last_known_epoch = 2;
        s.last_known_rev = 193;
        s.epoch_observation_count = 192;
        s.epoch_observations = rows[160..]
            .iter()
            .map(|r| serde_json::from_str::<Value>(r).unwrap())
            .collect();
    }
    (board, rows)
}

fn exercise(benchmark: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let (board, rows) = seed(&service, &session, [1, 7, 2, 6, 3, 4, 4, 4, 5, 2]);
    let compose = |q: &str| {
        service.compose_epoch_memories(&session, &ns, 2, &board, &[], &Default::default(), Some(q))
    };
    for (name, q, indices) in [
        ("memory-trend-return-192", RETURN, &[0, 3, 6][..]),
        ("memory-trend-rise-192", RISE, &[182, 184, 186, 188, 190]),
        ("memory-trend-fall-192", FALL, &[185, 187, 189, 191]),
        ("memory-trend-missing-192", MISSING, &[]),
    ] {
        let prompt = compose(q);
        let expected: Vec<_> = indices.iter().map(|&i| rows[i].clone()).collect();
        if benchmark {
            eprintln!(
                "{name} records={} hits={}/{}",
                prompt.len(),
                expected.iter().filter(|r| prompt.contains(r)).count(),
                expected.len()
            );
            crate::provider::perf::measure(name, 80, || {
                std::hint::black_box(compose(q));
            });
        } else {
            assert_eq!(prompt.len(), expected.len(), "{q}");
            assert_eq!(prompt, expected, "{q}");
            let (data, note) = short_prompt_data(&prompt, q, &board);
            assert!(note.contains("adjacent") && note.contains("unknown"));
            let steps = match q {
                RETURN => {
                    json!({"field":"reading","adjacent":["up","down"],"last_vs_first":"same"})
                }
                RISE => {
                    json!({"field":"reading","adjacent":["up","up","up","up"],"last_vs_first":"up"})
                }
                FALL => {
                    json!({"field":"reading","adjacent":["down","same","down"],"last_vs_first":"down"})
                }
                _ => Value::Null,
            };
            assert_eq!(data["observed_steps"], steps, "{q}");
        }
    }
    if benchmark {
        return;
    }
    session.lock().unwrap().epoch_observation_count += 1;
    assert!(compose(RETURN).is_empty());
    assert_eq!(compose(RISE).len(), 5);
    session.lock().unwrap().epoch_observations.swap(29, 30);
    assert!(compose(FALL).is_empty());
}

#[test]
fn memory_trend_requires_a_bounded_single_target_and_field() {
    for (q, n) in [
        (RETURN, 3),
        (FALL, 4),
        (RISE, 5),
        ("本局第２号仪表最近３次的读数是先降后升吗？不要操作。", 3),
        ("这一局右边的温度最近5次一直在上升吗？", 5),
    ] {
        assert!(
            endpoint_question(q).is_some_and(|s| s.span == Span::Recent(n)),
            "{q}"
        );
    }
    for q in [
        "中间那个最近三次读数有什么变化？",
        "本局一号仪表最近几次读数趋势如何？",
        "本局一号和二号最近三次读数有什么变化？",
        "本局三号仪表最近四次不同的读数有什么变化？",
        "本局一号仪表最近三次读数一直在上涨吗？再打开阀门",
        "本局一号仪表最近三次有什么变化？",
        "本局一号仪表最近六次读数有什么变化？",
        "本局一号仪表最近三次读数相差多少？",
        "本局一号仪表最近三次读数和现在有什么变化？",
    ] {
        assert!(endpoint_question(q).is_none(), "{q}");
    }
}

#[test]
fn memory_trend_cannot_skip_an_invalid_middle_reading_or_guess_a_field() {
    let mut board = panel();
    board["rev"] = json!(193);
    let rows = changing(&board);
    let series = endpoint_question(RISE).unwrap();
    let focus = |records: &[String]| focused_endpoints(records, &series, &board, 2);
    assert!(focus(&rows[183..]).is_none());
    for invalid in [
        rows[186].replace("reading", "pressure"),
        rows[186].replace("center", "right"),
        rows[186].replace("lab", "other"),
        rows[184].clone(),
    ] {
        let mut broken = rows[160..].to_vec();
        broken[26] = invalid;
        assert!(focus(&broken).is_none());
    }
    let mut sample = focus(&rows).unwrap().rows;
    for (r, v) in sample.iter_mut().zip([
        json!(u64::MAX),
        json!(u64::MAX - 1),
        json!(-1),
        json!(0),
        json!(0),
    ]) {
        let mut obs: Value = serde_json::from_str(r).unwrap();
        obs["seen"]["lab"]["gauges"][0]["reading"] = v;
        *r = obs.to_string();
    }
    let steps = |r: &[String]| short_prompt_data(r, RISE, &board).0["observed_steps"].clone();
    assert_eq!(
        steps(&sample)["adjacent"],
        json!(["down", "down", "up", "same"])
    );
    for r in &mut sample {
        *r = r.replace("\"reading\":", "\"pressure\":1,\"reading\":");
    }
    assert!(steps(&sample).is_null());
    for r in &mut sample {
        *r = r.replace("\"pressure\":1,", "");
    }
    sample[2] = sample[2].replace("\"reading\":-1", "\"reading\":-0.5");
    assert!(steps(&sample).is_null());
}

#[test]
fn memory_trend_returns_every_requested_revision_or_none() {
    exercise(false);
}

#[test]
#[ignore = "manual release benchmark for recent trend questions"]
fn perf_memory_trend_192() {
    exercise(true);
}
