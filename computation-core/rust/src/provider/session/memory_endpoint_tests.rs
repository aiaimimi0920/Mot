use super::*;
use crate::provider::memory_lookup_request::endpoint_question;
use crate::provider::session::memory_recall::focused_endpoints;
use crate::provider::store::MEMORY_HISTORY_LIMIT;

const FIRST: &str = "本局一号仪表最早和最后的读数分别是多少？";
const MIDDLE: &str = "本局中间那个第一次和最后一次看到的读数各是多少？";
const CHANGE: &str = "这一局二号仪表的读数最后比最初高还是低？";

fn exercise(benchmark: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let mut board = panel();
    board["rev"] = json!(193);
    let mut rows = changing(&board);
    // A -> B -> A is not a constant series. Keep both equal-valued endpoints.
    rows[6] = rows[0].replacen(r#""rev":2"#, r#""rev":8"#, 1);
    let write = |epoch, tag, kind, row: &str| {
        service
            .store
            .append_memory_with_id(&ns, "tenant", "player", "slot", epoch, tag, kind, row)
            .unwrap()
            .unwrap();
    };
    write(1, "lab", "passive", &rows[3]);
    for row in &rows {
        write(2, "lab", "passive", row);
    }
    {
        let mut s = session.lock().unwrap();
        s.memory_epoch = 2;
        s.last_known_epoch = 2;
        s.last_known_rev = 193;
        s.epoch_observation_count = 192;
        s.epoch_observations = rows[172..]
            .iter()
            .map(|row| serde_json::from_str::<Value>(row).unwrap())
            .collect();
    }
    let compose = |q: &str| {
        service.compose_epoch_memories(&session, &ns, 2, &board, &[], &Default::default(), Some(q))
    };
    for (name, q, indices) in [
        ("memory-endpoints-number-192", FIRST, [0, 6]),
        ("memory-endpoints-position-192", MIDDLE, [1, 190]),
        ("memory-endpoints-change-192", CHANGE, [1, 190]),
    ] {
        let prompt = compose(q);
        if benchmark {
            eprintln!(
                "{name} records={} first_target={} second_target={}",
                prompt.len(),
                prompt.contains(&rows[indices[0]]),
                prompt.contains(&rows[indices[1]])
            );
            crate::provider::perf::measure(name, 80, || {
                std::hint::black_box(compose(q));
            });
        } else {
            assert_eq!(prompt.len(), 2, "{q}");
            assert_eq!(prompt, indices.map(|i| rows[i].clone()), "{q}");
            let (_, note) = crate::provider::llm::short_prompt_snapshot(&prompt, q, &board);
            assert!(
                note.contains("first and last direct observations") && note.contains("unknown")
            );
        }
    }
    if benchmark {
        return;
    }
    assert!(compose("本局四号仪表最早和最后的读数分别是多少？").is_empty());
    session.lock().unwrap().epoch_observation_count += 1;
    let incomplete = compose(FIRST);
    assert!(incomplete.is_empty());
    let (_, note) = crate::provider::llm::short_prompt_snapshot(&incomplete, FIRST, &board);
    assert!(note.contains("answer unknown"));
    session.lock().unwrap().epoch_observation_count -= 1;
    session.lock().unwrap().epoch_observations.swap(0, 1);
    assert!(compose(FIRST).is_empty());
    session.lock().unwrap().epoch_observations.swap(0, 1);
    write(2, "lab", "episodic", &rows[0]);
    assert_eq!(compose(FIRST).len(), 2);
    write(2, "other", "passive", &rows[0]);
    assert!(service
        .store
        .epoch_sightings(&ns, 2, "lab", MEMORY_HISTORY_LIMIT)
        .is_none());
    assert!(compose(FIRST).is_empty());
}

#[test]
fn memory_endpoint_requires_a_single_explicit_epoch_question() {
    for q in [
        "本局第２号的读数最后一次比第一次变化了多少？只答数字或未知。",
        "本局左边的仪表最早和最后的温度各多少？",
        "这一局右侧的压力最后比最初相差多少？",
    ] {
        assert!(endpoint_question(q).is_some(), "{q}");
    }
    for q in [
        "一号仪表最早和最后的读数分别是多少？",
        "上局一号仪表最早和最后的读数分别是多少？",
        "本局左边和中间最早和最后的读数分别是多少？",
        "本局一号仪表最早和最后的读数分别是多少？再打开一号",
        "本局第一次和最后一次看到的读数各是多少？",
        "本局第一个仪表的读数一直在升高吗？",
        "本局二号仪表的读数现在比最初高还是低？",
        "本局一号仪表开门后最早和最后的读数分别是多少？",
    ] {
        assert!(endpoint_question(q).is_none(), "{q}");
    }
}

#[test]
fn memory_endpoint_rejects_partial_ambiguous_or_out_of_range_observations() {
    let mut board = panel();
    board["rev"] = json!(193);
    let rows = changing(&board);
    let focus = |records: &[String]| {
        focused_endpoints(records, &endpoint_question(MIDDLE).unwrap(), &board, 2)
    };
    assert!(focus(&rows).is_some());
    assert!(focus(&rows[1..]).is_none());
    assert!(focus(&rows[..4]).is_none());
    for (i, replacement) in [
        (1, rows[1].replace("reading", "pressure")),
        (4, rows[4].replace("center", "right")),
        (4, rows[4].replace("lab", "archive")),
        (4, rows[4].replace(r#""rev":6"#, r#""rev":5"#)),
        (4, String::from("not an observation")),
        (191, rows[191].replace(r#""rev":193"#, r#""rev":194"#)),
    ] {
        let mut altered = rows.clone();
        altered[i] = replacement;
        assert!(focus(&altered).is_none(), "{}", altered[i]);
    }
}

#[test]
fn memory_endpoint_never_treats_a_rolling_window_as_a_whole_epoch() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let mut board = panel();
    let count = MEMORY_HISTORY_LIMIT + 1;
    board["rev"] = json!(count + 1);
    let rows = changing(&board);
    for i in 0..count {
        let mut obs: Value = serde_json::from_str(&rows[i % rows.len()]).unwrap();
        obs["rev"] = json!(i + 2);
        service
            .store
            .append_memory_with_id(
                &ns,
                "tenant",
                "player",
                "slot",
                2,
                "lab",
                "passive",
                &obs.to_string(),
            )
            .unwrap()
            .unwrap();
        if i >= count - 32 {
            session.lock().unwrap().epoch_observations.push_back(obs);
        }
    }
    {
        let mut s = session.lock().unwrap();
        s.memory_epoch = 2;
        s.last_known_epoch = 2;
        s.last_known_rev = count as u64 + 1;
        s.epoch_observation_count = count as u64;
    }
    let stored = service
        .store
        .epoch_sightings(&ns, 2, "lab", MEMORY_HISTORY_LIMIT)
        .unwrap();
    assert!(!stored.is_empty() && stored.len() < count);
    // Pruning outside the live suffix cannot invalidate the two most recent
    // middle sightings, but an old target needs a provably complete history.
    let pair = |q| {
        service.compose_epoch_memories(&session, &ns, 2, &board, &[], &Default::default(), Some(q))
    };
    let recent = pair("本局中间那个最近两次的读数分别是多少？");
    assert_eq!(
        recent,
        [
            stored[stored.len() - 5].clone(),
            stored[stored.len() - 3].clone()
        ]
    );
    assert!(pair("本局一号仪表最近两次的读数分别是多少？").is_empty());
    assert!(service
        .compose_epoch_memories(
            &session,
            &ns,
            2,
            &board,
            &[],
            &Default::default(),
            Some(MIDDLE)
        )
        .is_empty());
}

#[test]
fn memory_endpoint_composition_requires_current_complete_history() {
    exercise(false);
}

#[test]
#[ignore = "manual release benchmark for same-epoch endpoints"]
fn perf_memory_endpoints_192() {
    exercise(true);
}
