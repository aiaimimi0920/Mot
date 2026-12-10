use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

const PAIR: &str =
    "Which tool does the pier foreman need; how do we switch on the platform lantern?";
const SPOKEN_PAIR: &str =
    "Which tool does the pier foreman need？ how do we switch on the platform lantern?";
const TOOL: &str = "先把裂纹扳手交给工头，才会放下跳板。";
const LANTERN: &str = "月台灯的配电盒用紫色摇杆。";

fn records() -> Vec<String> {
    [TOOL.to_owned(), LANTERN.to_owned()]
        .into_iter()
        .chain((0..40).map(|i| format!("The foreman posted a pier platform lantern report {i}.")))
        .chain((0..8).map(|i| format!("野鸭巡查记录 {i}。")))
        .collect()
}

fn encode_primary_and_docs(listener: &TcpListener, count: usize, text: &str) {
    let rows = |value: &Value| value["input"].as_array().unwrap().clone();
    let (stream, query) = accept_memory_json(listener, "/api/embed", None);
    assert_eq!(rows(&query).len(), 1);
    assert!(rows(&query)[0].as_str().unwrap().ends_with(text));
    respond(stream, json!({"embeddings":[[1,0,0]]}));
    for batch in (0..count).collect::<Vec<_>>().chunks(12) {
        let (stream, request) = accept_memory_json(listener, "/api/embed", None);
        let input = rows(&request);
        assert_eq!(input.len(), batch.len());
        let vectors: Vec<_> = input
            .iter()
            .map(|text| match text.as_str().unwrap() {
                TOOL => [0.0, 1.0, 0.0],
                LANTERN => [0.0, 0.0, 1.0],
                text if text.starts_with("野鸭") => [0.0, 0.2, 0.2],
                _ => [1.0, 0.2, 0.2],
            })
            .collect();
        respond(stream, json!({"embeddings":vectors}));
    }
}

fn accept_pair(listener: &TcpListener, first_tail: &str) -> TcpStream {
    let (stream, body) = accept_memory_json(listener, "/api/embed", None);
    let input = body["input"].as_array().unwrap();
    assert_eq!(input.len(), 2);
    assert!(input[0].as_str().unwrap().ends_with(first_tail));
    assert!(input[1]
        .as_str()
        .unwrap()
        .ends_with("the platform lantern?"));
    assert!(input
        .iter()
        .all(|text| !text.as_str().unwrap().contains(TOOL)));
    stream
}

#[test]
fn memory_local_clause_pair_reaches_the_prompt_and_replays_only_authorized_evidence() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let cfg = MemorySearchConfig::default()
        .with_local_embedding(&listener.local_addr().unwrap().to_string(), "fixture")
        .unwrap();
    let remote = MemoryRemote::new(cfg);
    let source = records();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            encode_primary_and_docs(&listener, source.len(), SPOKEN_PAIR);
            respond(
                accept_pair(&listener, "the pier foreman need？"),
                json!({"embeddings":[[0,1,0],[0,0,1]]}),
            );
        });
        let attempt = remote.start("scope", &|| true).unwrap();
        let mut captured = memory_recall::GoalRanks::default();
        let initial = memory_recall::select_ranked(
            source.clone(),
            SPOKEN_PAIR,
            "",
            memory_recall::Ranking::Remote(&attempt, Some(&mut captured)),
        );
        assert_eq!(initial.len(), 24);
        assert_eq!(&initial[..2], &source[..2]);
        assert!(initial.ends_with(&source[source.len() - 4..]));
        let replay = memory_recall::select_ranked(
            source[1..].to_vec(),
            SPOKEN_PAIR,
            "",
            memory_recall::Ranking::Continue(&captured),
        );
        assert_eq!(replay.first().unwrap(), LANTERN);
        assert!(!replay.iter().any(|text| text == TOOL));
    });
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}

#[test]
fn memory_local_clause_cluster_adds_one_record_only_if_support_is_authorized_and_selected() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let cfg = MemorySearchConfig::default()
        .with_local_embedding(&listener.local_addr().unwrap().to_string(), "fixture")
        .unwrap();
    let remote = MemoryRemote::new(cfg);
    let source: Vec<_> = (0..48).map(|i| format!("日志条目 {i}")).collect();
    let vector = |text: &str| {
        let score: f64 = match text {
            "日志条目 47" => 0.610,
            "日志条目 46" => 0.605,
            "日志条目 0" => 0.600,
            "日志条目 39" | "日志条目 40" | "日志条目 41" | "日志条目 42" => 0.250,
            _ => 0.0,
        };
        if text == "日志条目 45" {
            [0.0, 1.0, 0.0]
        } else if text == "日志条目 1" {
            [0.0, 0.2, 0.96_f64.sqrt()]
        } else {
            [score, 0.0, (1.0 - score.powi(2)).sqrt()]
        }
    };
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let (stream, query) = accept_memory_json(&listener, "/api/embed", None);
            assert!(query["input"][0].as_str().unwrap().ends_with(SPOKEN_PAIR));
            respond(stream, json!({"embeddings":[[0,0,1]]}));
            for _ in 0..4 {
                let (stream, request) = accept_memory_json(&listener, "/api/embed", None);
                let input = request["input"].as_array().unwrap();
                assert_eq!(input.len(), 12);
                let vectors: Vec<_> = input
                    .iter()
                    .map(|text| vector(text.as_str().unwrap()))
                    .collect();
                respond(stream, json!({"embeddings":vectors}));
            }
            respond(
                accept_pair(&listener, "the pier foreman need？"),
                json!({"embeddings":[[1,0,0],[0,1,0]]}),
            );
        });
        let attempt = remote.start("scope", &|| true).unwrap();
        let mut captured = memory_recall::GoalRanks::default();
        let initial = memory_recall::select_ranked(
            source.clone(),
            SPOKEN_PAIR,
            "",
            memory_recall::Ranking::Remote(&attempt, Some(&mut captured)),
        );
        assert!(initial.contains(&source[0]), "{initial:?}");
        assert_eq!(initial.len(), 24);
        assert!(source[45..].iter().all(|text| initial.contains(text)));

        for removed in [0, 45, 46, 47] {
            let mut authorized = source.clone();
            let revoked = authorized.remove(removed);
            let replay = memory_recall::select_ranked(
                authorized,
                SPOKEN_PAIR,
                "",
                memory_recall::Ranking::Continue(&captured),
            );
            assert!(!replay.contains(&revoked), "removed {removed}");
            assert!(!replay.contains(&source[0]), "removed {removed}");
        }
        let mut changed = source.clone();
        changed.extend((48..80).map(|i| format!("日志条目 {i}")));
        let replay = memory_recall::select_ranked(
            changed,
            SPOKEN_PAIR,
            "",
            memory_recall::Ranking::Continue(&captured),
        );
        assert!(
            !replay.contains(&source[0]),
            "leaders must already be selected, not merely authorized"
        );
    });
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}

#[test]
fn memory_local_clause_pair_failure_keeps_base_ranks_but_stop_and_clear_invalidate_them() {
    for scenario in [
        "malformed",
        "bad_dimension",
        "timeout",
        "stop",
        "clear",
        "shallow",
        "paid",
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let config = match scenario {
            "paid" => MemorySearchConfig::cohere(
                &format!("http://{address}"),
                "fixture-memory-key".into(),
                "",
                "paid-ranker",
            )
            .unwrap(),
            _ => MemorySearchConfig::default(),
        };
        let remote = MemoryRemote::new(
            config
                .with_local_embedding(&address.to_string(), "fixture")
                .unwrap(),
        );
        let mut source = records();
        if scenario == "shallow" {
            source.truncate(23);
        }
        let live = AtomicBool::new(true);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                encode_primary_and_docs(&listener, source.len(), PAIR);
                if matches!(scenario, "shallow" | "paid") {
                    return;
                }
                let stream = accept_pair(&listener, "the pier foreman need");
                let response = match scenario {
                    "clear" => {
                        remote.clear_local_cache();
                        json!({"embeddings":[[0,1,0],[0,0,1]]})
                    }
                    "stop" => {
                        live.store(false, Ordering::SeqCst);
                        json!({"embeddings":[[0,1,0],[0,0,1]]})
                    }
                    "bad_dimension" => json!({"embeddings":[[0,1,0],[1,0]]}),
                    "timeout" => {
                        std::thread::sleep(Duration::from_millis(300));
                        return;
                    }
                    _ => json!({"embeddings":[[0,1,0]]}),
                };
                respond(stream, response);
            });
            let is_live = || live.load(Ordering::SeqCst);
            let attempt = remote.start("scope", &is_live).unwrap();
            let found = attempt.vector_matches(PAIR, &source);
            assert!(found.clauses.is_empty(), "{scenario}");
            assert!(found.clause_cluster.is_none(), "{scenario}");
            assert_eq!(
                found.primary.is_empty(),
                matches!(scenario, "stop" | "clear"),
                "{scenario}"
            );
        });
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
    }
}
