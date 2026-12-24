use super::*;
use crate::provider::memory_lookup_request::Statistic;

const RARE: &str = "本局一号仪表最近三次读数中，哪一次最高？";
const TIES: &str = "本局中间那个最近五次的读数最高和最低分别是多少？";
const DROP: &str = "这一局三号仪表的读数最近四次中哪一次变化最大？";
const ABOVE: &str = "本局二号仪表最近五次读数中，第一次超过-6的是第几次？";
const SHORT: &str = "本局左侧的仪表最近四次读数最低是多少？";

fn exercise(benchmark: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    // The right gauge drops 30 then rises 24. Its earlier 93 is outside
    // the requested four observations; do not use it for the first delta.
    let (board, rows) = seed(&service, &session, [-6, 93, 8, 10, 8, -20, -6, 4, 0, 5]);
    let compose = |q: &str| {
        service.compose_epoch_memories(&session, &ns, 2, &board, &[], &Default::default(), Some(q))
    };
    for (name, q, indices) in [
        ("memory-extrema-rare-192", RARE, &[0, 3, 6][..]),
        ("memory-extrema-ties-192", TIES, &[182, 184, 186, 188, 190]),
        ("memory-extrema-drop-192", DROP, &[185, 187, 189, 191]),
        (
            "memory-extrema-above-192",
            ABOVE,
            &[182, 184, 186, 188, 190],
        ),
        ("memory-extrema-short-192", SHORT, &[]),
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
            continue;
        }
        assert_eq!(prompt.len(), expected.len(), "{q}");
        assert_eq!(prompt, expected, "{q}");
        let (data, note) = short_prompt_data(&prompt, q, &board);
        assert!(note.contains("unknown") && note.contains("oldest"));
        let stat = match q {
            RARE => json!({"field":"reading","highest_at":[2],"lowest_at":[1,3]}),
            TIES => json!({"field":"reading","highest_at":[2,3],"lowest_at":[1,4]}),
            DROP => json!({"field":"reading","max_abs_change":"30","intervals":[[1,2]]}),
            ABOVE => json!({"field":"reading","threshold":-6,"first_above":2}),
            _ => Value::Null,
        };
        assert_eq!(data["observed_statistic"], stat, "{q}");
        assert!(data.get("observed_steps").is_none());
    }
    if benchmark {
        return;
    }
    let q = ABOVE.replace("-6", "8");
    let (data, _) = short_prompt_data(&compose(&q), &q, &board);
    assert_eq!(
        data["observed_statistic"],
        json!({"field":"reading","threshold":8,"first_above":null})
    );
    session.lock().unwrap().epoch_observations.swap(29, 30);
    assert!(compose(DROP).is_empty());
}

#[test]
fn memory_extrema_grammar_requires_one_bounded_statistic() {
    for (q, stat) in [
        (
            "本局第２号仪表最近３次中哪一次读数最低？",
            Statistic::Extrema,
        ),
        (
            "本局中间那个最近四次温度最高值是多少？只答数字。",
            Statistic::Extrema,
        ),
        (
            "这一局右边的压力最近5次最大变化幅度是多少？",
            Statistic::LargestChange,
        ),
        (
            "本局三号仪表最近五次读数首次超过12是哪一次？",
            Statistic::FirstAbove(12),
        ),
    ] {
        assert_eq!(
            endpoint_question(q).and_then(|s| s.statistic),
            Some(stat),
            "{q}"
        );
    }
    for q in [
        "本局一号仪表最近三次读数中，哪一次最高？然后去操作它",
        "二号仪表最近三次读数最高是多少？",
        "本局三号最近三次最高是多少？",
        "本局三号最近三次读数中，第一次超过2.5的是第几次？",
        "本局一号最近三次读数中，首次超过9223372036854775808的是第几次？",
        "本局一号最近三次读数中，首次超过10或20的是第几次？",
        "本局一号和二号最近四次读数最低是多少？",
        "本局左边的仪表最近四次读数中哪两次之间变化最大？",
        "本局二号最近四次读数中哪次涨幅最大？",
        "本局一号仪表读数第一次超过10是哪一次？",
        "本局一号仪表最近六次读数最高是多少？",
    ] {
        assert!(endpoint_question(q).is_none(), "{q}");
    }
}

#[test]
fn memory_extrema_preserves_zero_ties_and_full_width_integer_differences() {
    let board = panel();
    let source = changing(&board);
    let summarize = |values: [Value; 3], question: &str| {
        let mut sample = vec![];
        for (i, value) in values.into_iter().enumerate() {
            let mut row: Value = serde_json::from_str(&source[i * 3]).unwrap();
            row["seen"]["lab"]["gauges"][0]["reading"] = value;
            sample.push(row.to_string());
        }
        short_prompt_data(&sample, question, &board).0["observed_statistic"].clone()
    };
    let jump = "本局一号仪表最近三次读数哪次变化最大？";
    let stat = summarize([json!(i64::MIN), json!(u64::MAX), json!(i64::MIN)], jump);
    assert_eq!(
        stat,
        json!({"field":"reading","max_abs_change":"27670116110564327423","intervals":[[1,2],[2,3]]})
    );
    let flat = summarize([json!(0), json!(0), json!(0)], jump);
    assert_eq!(
        flat,
        json!({"field":"reading","max_abs_change":"0","intervals":[]})
    );
    let first = summarize(
        [json!(1), json!(2), json!(1)],
        "本局一号仪表最近三次读数首次超过0是哪一次？",
    );
    assert_eq!(first["first_above"], 1);
    assert!(summarize([json!(0), json!(1.5), json!(2)], RARE).is_null());
}

#[test]
fn memory_extrema_limits_ordinals_ties_and_deltas_to_the_requested_sightings() {
    exercise(false);
}

#[test]
#[ignore = "manual release benchmark for recent extrema and event locations"]
fn perf_memory_extrema_192() {
    exercise(true);
}
