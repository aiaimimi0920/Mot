use super::*;

const RARE: &str = "本局一号和二号仪表最近三次读数中，谁的最大单次变化更大？";
const STEP: &str = "本局三号与二号各自最近三次读数，谁的最大单次变化更大？";
const DROP: &str = "这一局三号和二号的读数最近３次谁的最大单次降幅更大？";
const RANGE: &str = "本局中间和右边最近三次读数，谁的波动范围更小？";
const ABOVE: &str = "本局一号和三号最近3次读数中，谁先超过2？";
const MISSING: &str = "本局二号和四号最近三次读数，谁先超过2？";

fn exercise(benchmark: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    // Gauge 2 spans 16 but moves only 8 per step. Gauge 3 drops 12,
    // then recovers. The two earlier 99s must not affect either score.
    let (board, rows) = seed(&service, &session, [0, 0, 99, 99, 0, 10, 8, -2, 16, 10]);
    let compose = |q: &str| {
        service.compose_epoch_memories(&session, &ns, 2, &board, &[], &Default::default(), Some(q))
    };
    let interleaved = &[186, 187, 188, 189, 190, 191][..];
    for (name, q, indices) in [
        (
            "memory-compare-rare-192",
            RARE,
            &[0, 3, 6, 186, 188, 190][..],
        ),
        ("memory-compare-step-192", STEP, interleaved),
        ("memory-compare-drop-192", DROP, interleaved),
        ("memory-compare-range-192", RANGE, interleaved),
        ("memory-compare-above-192", ABOVE, &[0, 3, 6, 187, 189, 191]),
        ("memory-compare-missing-192", MISSING, &[]),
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
        assert!(note.contains("each target") && note.contains("unknown"));
        let stat = &data["observed_statistic"];
        if q == MISSING {
            assert!(stat.is_null());
            continue;
        }
        let (metric, ids, scores, leader) = match q {
            RARE => ("max_abs_change", [1, 2], ["3", "8"], 2),
            STEP => ("max_abs_change", [2, 3], ["8", "12"], 3),
            DROP => ("max_drop", [2, 3], ["0", "12"], 3),
            RANGE => ("range", [2, 3], ["16", "12"], 3),
            // Gauge 1's second sighting predates gauge 3's first in its window.
            ABOVE => ("first_above_rev", [1, 3], ["5", "189"], 1),
            _ => unreachable!(),
        };
        assert_eq!(stat["field"], "reading");
        assert_eq!(stat["id_field"], "gauge_number");
        assert_eq!(stat["metric"], metric);
        assert_eq!(
            stat["by_id"],
            json!([{"id":ids[0],"value":scores[0]},{"id":ids[1],"value":scores[1]}])
        );
        assert_eq!(stat["leaders"], json!([leader]));
    }
    if benchmark {
        return;
    }
    for (threshold, leaders) in [(3, json!([3])), (10, json!([]))] {
        let q = ABOVE.replace("超过2", &format!("超过{threshold}"));
        let stat = &short_prompt_data(&compose(&q), &q, &board).0["observed_statistic"];
        assert_eq!(stat["threshold"], threshold);
        assert!(stat["by_id"][0]["value"].is_null());
        assert_eq!(stat["leaders"], leaders);
    }
    assert!(compose("本局二号和中间最近三次读数谁先超过2？").is_empty());
    session.lock().unwrap().epoch_observation_count += 1;
    assert!(compose(RARE).is_empty());
    assert_eq!(compose(STEP).len(), 6);
    session.lock().unwrap().epoch_observations.swap(29, 30);
    assert!(compose(STEP).is_empty());
}

#[test]
fn memory_compare_requires_a_bounded_explicit_metric_and_two_targets() {
    for q in [
        RARE,
        STEP,
        RANGE,
        DROP,
        ABOVE,
        "本局两侧各最近三次温度谁先超过-12？不要操作。",
        "本局第２号和第３号最近三次得分谁的极差更小？",
    ] {
        assert!(
            endpoint_question(q).is_some_and(|s| s.other.is_some() && s.span == Span::Recent(3)),
            "{q}"
        );
    }
    for q in [
        "二号和三号最近三次读数谁先超过2？",
        "本局二号最近三次读数谁先超过2？",
        "本局二号和三号最近三次谁先超过2？",
        "本局二号和三号最近四次读数谁先超过2？",
        "本局二号和三号最近三次读数谁先超过2.5？",
        "本局二号和三号最近三次读数谁先超过01？",
        "本局二号和三号最近三次读数谁先超过2？再开门",
        "本局二号和三号最近三次读数谁变化最快？",
        "本局二号和三号最近三次读数谁更稳定？",
        "本局一号和二号和三号最近三次读数谁的极差更小？",
    ] {
        assert!(endpoint_question(q).is_none(), "{q}");
    }
}

#[test]
fn memory_compare_handles_ties_no_drops_and_ambiguous_series() {
    let mut board = panel();
    board["rev"] = json!(193);
    let source = changing(&board);
    let mut sample = source[186..].to_vec();
    for (row, value) in sample.iter_mut().zip([
        i128::from(i64::MIN),
        -1,
        i128::from(u64::MAX),
        -1,
        i128::from(u64::MAX),
        -1,
    ]) {
        let mut obs: Value = serde_json::from_str(row).unwrap();
        obs["seen"]["lab"]["gauges"][0]["reading"] = json!(value);
        *row = obs.to_string();
    }
    let stat = |r: &[String], q| short_prompt_data(r, q, &board).0["observed_statistic"].clone();
    assert_eq!(
        stat(&sample, STEP)["by_id"][0]["value"],
        "27670116110564327423"
    );
    assert_eq!(stat(&sample, DROP)["leaders"], json!([]));
    assert_eq!(stat(&sample, RANGE)["leaders"], json!([3]));
    assert!(stat(&sample[1..], STEP).is_null());
    for replacement in [
        sample[0].replace("reading", "pressure"),
        sample[0].replace("\"reading\":", "\"pressure\":2,\"reading\":"),
        source[0].clone(),
        source[185].clone(),
        sample[1].clone(),
    ] {
        let mut broken = sample.clone();
        broken[0] = replacement;
        assert!(stat(&broken, STEP).is_null());
    }
    sample.insert(0, source[185].clone());
    assert!(stat(&sample, STEP).is_null());
    let flat: Vec<_> = source[186..]
        .iter()
        .map(|r| {
            let mut obs: Value = serde_json::from_str(r).unwrap();
            obs["seen"]["lab"]["gauges"][0]["reading"] = json!(0);
            obs.to_string()
        })
        .collect();
    assert_eq!(stat(&flat, STEP)["leaders"], json!([2, 3]));
}

#[test]
fn memory_compare_selects_three_per_target_in_revision_order() {
    exercise(false);
}

#[test]
#[ignore = "manual release benchmark for comparing two recent windows"]
fn perf_memory_compare_192() {
    exercise(true);
}
