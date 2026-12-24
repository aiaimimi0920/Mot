use super::*;
use crate::provider::memory_lookup_request::{endpoint_question, Span};
use crate::provider::session::memory_recall::focused_endpoints;

const RARE: &str = "本局一号仪表最近两次的读数分别是多少？";
const MIDDLE: &str = "本局中间那个最后两次看到的读数各是多少？";
const CHANGE: &str = "这一局二号仪表的读数最后一次比上一次变化了多少？";
const SAME: &str = "本局右侧的仪表最近两次读数相差多少？";

fn exercise(benchmark: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let mut board = panel();
    board["rev"] = json!(193);
    let mut rows = changing(&board);
    // The newest two sightings of gauge 3 have identical values, separated by
    // a sighting of gauge 2. They must not collapse to one graph representative.
    rows[191] = rows[189].replacen(r#""rev":191"#, r#""rev":193"#, 1);
    let write = |epoch, tag, kind, row: &str| {
        service
            .store
            .append_memory_with_id(&ns, "tenant", "player", "slot", epoch, tag, kind, row)
            .unwrap()
            .unwrap();
    };
    write(1, "lab", "passive", &rows[0]);
    for row in &rows {
        write(2, "lab", "passive", row);
    }
    write(2, "lab", "episodic", &rows[0]);
    {
        let mut s = session.lock().unwrap();
        s.memory_epoch = 2;
        s.last_known_epoch = 2;
        s.last_known_rev = 193;
        s.epoch_observation_count = 192;
        s.epoch_observations = rows[160..]
            .iter()
            .map(|row| serde_json::from_str::<Value>(row).unwrap())
            .collect();
    }
    let compose = |q: &str| {
        service.compose_epoch_memories(&session, &ns, 2, &board, &[], &Default::default(), Some(q))
    };
    for (name, q, indices) in [
        ("memory-recent-rare-192", RARE, [3, 6]),
        ("memory-recent-position-192", MIDDLE, [188, 190]),
        ("memory-recent-change-192", CHANGE, [188, 190]),
        ("memory-recent-same-192", SAME, [189, 191]),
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
                note.contains("two most recent direct observations") && note.contains("unknown")
            );
            assert!(!note.contains("first and last direct observations"));
        }
    }
    if benchmark {
        return;
    }
    session.lock().unwrap().epoch_observations.swap(29, 30);
    assert!(compose(MIDDLE).is_empty());
    session.lock().unwrap().epoch_observations.swap(29, 30);
    session.lock().unwrap().last_known_rev += 1;
    assert!(compose(SAME).is_empty());
    session.lock().unwrap().last_known_rev -= 1;
    session
        .lock()
        .unwrap()
        .epoch_refreshes
        .push_back(json!({"rev":193,"entity_refresh":true}));
    assert!(compose(CHANGE).is_empty());
    session.lock().unwrap().epoch_refreshes.pop_back();
    // The rare target needs a cold prefix. A missing write outside the hot
    // suffix means its previous reading is no longer established.
    session.lock().unwrap().epoch_observation_count += 1;
    assert!(compose(RARE).is_empty());
    assert_eq!(compose(MIDDLE).len(), 2);
    session.lock().unwrap().epoch_observation_count -= 1;
    session.lock().unwrap().epoch_observations.pop_front();
    assert!(compose(MIDDLE).is_empty());
    session
        .lock()
        .unwrap()
        .epoch_observations
        .push_front(serde_json::from_str(&rows[160]).unwrap());
    write(2, "other", "passive", &rows[0]);
    assert!(compose(MIDDLE).is_empty());
}

#[test]
fn memory_recent_pair_grammar_is_a_single_explicit_epoch_and_target() {
    for q in [
        RARE,
        MIDDLE,
        SAME,
        CHANGE,
        "本局第２号仪表倒数第二次和最后一次的读数各多少？只答数字或未知。",
        "这一局右边的温度最近一次比上一次高还是低？",
    ] {
        assert!(
            endpoint_question(q).is_some_and(|pair| pair.span == Span::Recent(2)),
            "{q}"
        );
    }
    for q in [
        "二号仪表最近两次的读数分别是多少？",
        "上局二号仪表最近两次的读数分别是多少？",
        "本局一号和二号最近两次的读数分别是多少？",
        "本局左边那个最近两次不同的读数分别是多少？",
        "本局右侧的仪表最近三次读数相差多少？",
        "本局二号仪表的读数现在比上一次高还是低？",
        "本局二号仪表最近两次读数相差多少？再去打开阀门",
        "本局最近两次的读数分别是多少？",
        "本局一号仪表最近两次读数高还是低？",
    ] {
        assert!(endpoint_question(q).is_none(), "{q}");
    }
}

#[test]
fn memory_recent_pair_does_not_skip_an_invalid_or_missing_previous_reading() {
    let mut board = panel();
    board["rev"] = json!(193);
    let rows = changing(&board);
    let pair = endpoint_question(MIDDLE).unwrap();
    let focus = |records: &[String]| focused_endpoints(records, &pair, &board, 2);
    assert!(focus(&rows[188..]).is_some());
    assert!(focus(&rows[189..]).is_none());
    for (i, replacement) in [
        (188, rows[188].replace("reading", "pressure")),
        (188, rows[188].replace("center", "left")),
        (188, rows[188].replace("lab", "other")),
        (190, rows[190].replace(r#""rev":192"#, r#""rev":191"#)),
        (191, rows[191].replace(r#""rev":193"#, r#""rev":194"#)),
    ] {
        let mut altered = rows.clone();
        altered[i] = replacement;
        assert!(focus(&altered).is_none(), "{}", altered[i]);
    }
}

#[test]
fn memory_recent_pair_returns_two_revisions_not_two_distinct_values() {
    exercise(false);
}

#[test]
#[ignore = "manual release benchmark for the two latest sightings of one target"]
fn perf_memory_recent_pair_192() {
    exercise(true);
}
