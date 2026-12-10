use super::reaction_tests::{
    accept_request, context, finish_plan, fixture_with_memory, push_context,
};
use super::*;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
};

const SEMANTIC: &str = "azure latch requires the copper rod";
const QUERY: &str = "怎样解开封印";

#[path = "memory_archive_vector_tests.rs"]
mod archive_vector;
#[path = "memory_compound_vector_wire_tests.rs"]
mod compound_vector;
#[path = "memory_goal_recall_tests.rs"]
mod goal_recall;

#[test]
fn memory_hybrid_routes_keep_explicit_intent_and_ground_references() {
    let state = "azure latch";
    let explicit = memory_rank::query_routes("use the ruby beacon", state);
    let referential = memory_rank::query_routes("use it", state);
    assert_eq!(explicit.terms.len(), 1);
    assert!(referential
        .terms
        .iter()
        .any(|terms| terms.contains("azure")));
    assert_eq!(referential.clause_count, 0);
    assert_eq!(
        memory_rank::query_routes("amber key; ruby beacon", state)
            .terms
            .len(),
        3
    );
    assert_eq!(
        memory_rank::fuse(4, [(vec![0, 1], 1.0), (vec![2, 1], 1.0)]),
        [1, 2, 0]
    );
}

#[test]
fn memory_hybrid_graph_finds_unmatched_evidence_without_crossing_timeline() {
    let observation = |rev, timeline, id, detail| {
        json!({"rev":rev,"timeline":timeline,"seen":{"target":{"door_id":id,"note":detail}}})
            .to_string()
    };
    let old = observation(1, "x", 7, "copper latch");
    let other_timeline = observation(2, "y", 7, "silver latch");
    let other_id = observation(3, "x", 8, "amber latch");
    let mut records = vec![old.clone(), other_timeline.clone(), other_id.clone()];
    records.extend((4..44).map(|i| format!("weather report {i}")));
    records.push(observation(44, "x", 7, "north gate"));
    let actual = memory_recall::select_hybrid(records, "north gate", "", None);
    assert!(actual.contains(&old));
    assert!(!actual.contains(&other_timeline));
    assert!(!actual.contains(&other_id));
}

#[test]
fn memory_hybrid_fuzzy_defers_format_variants_but_never_rewrites_facts() {
    let observation = |rev, label, reward| {
        json!({"rev":rev,"timeline":"world","seen":{"chests":[{"chest_number":2,"label":label,"reward_yuan":reward}]}}).to_string()
    };
    let contradictory = observation(1, "2号宝箱!", 100);
    let mut records = vec![contradictory.clone()];
    records.extend((2..40).map(|rev| {
        observation(
            rev,
            if rev % 2 == 0 {
                " 2 号宝箱！ "
            } else {
                "2号宝箱"
            },
            10,
        )
    }));
    let a = memory_graph::Evidence::parse(&records[1]).unwrap();
    let b = memory_graph::Evidence::parse(&records[2]).unwrap();
    let changed = memory_graph::Evidence::parse(&contradictory).unwrap();
    assert!(a.near_repeat(&b));
    assert!(!a.near_repeat(&changed));
    let different_label = memory_graph::Evidence::parse(&observation(3, "2号铁箱", 10)).unwrap();
    assert!(!different_label.near_repeat(&b));
    assert_eq!(
        memory_graph::ranking_representatives(&[Some(a), Some(b), Some(changed)]),
        [0, 1, 2],
        "display variants may be distinct search terms even when they are fuzzy repeats"
    );
    let output = memory_recall::select_hybrid(records.clone(), "2号宝箱", "", None);
    assert!(output.contains(&contradictory));
    assert_eq!(output.len(), 24);
    assert_eq!(output.last(), records.last());
}

fn accept_json(listener: &TcpListener, path: &str) -> (TcpStream, Value) {
    accept_memory_json(listener, path, Some("Bearer fixture-memory-key"))
}

fn accept_memory_json(
    listener: &TcpListener,
    path: &str,
    auth: Option<&str>,
) -> (TcpStream, Value) {
    let deadline = Instant::now() + Duration::from_secs(3);
    let (stream, _) = loop {
        match listener.accept() {
            Ok(conn) => break conn,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => panic!("missing {path}: {e}"),
        }
    };
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert!(line.starts_with(&format!("POST {path} ")));
    let mut len = None;
    let mut authorization = None;
    loop {
        line.clear();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some((key, value)) = line.split_once(':') {
            if key.eq_ignore_ascii_case("content-length") {
                len = Some(value.trim().parse().unwrap());
            }
            if key.eq_ignore_ascii_case("authorization") {
                authorization = Some(value.trim().to_owned());
            }
        }
    }
    assert_eq!(authorization.as_deref(), auth);
    let mut bytes = vec![0; len.unwrap()];
    reader.read_exact(&mut bytes).unwrap();
    (stream, serde_json::from_slice(&bytes).unwrap())
}

#[test]
fn memory_local_preload_only_calls_loopback_without_taking_recall_permit() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap().to_string();
    assert!(MemoryRemote::new(MemorySearchConfig::default())
        .preload_local_model()
        .is_none());
    let paid = || {
        MemorySearchConfig::cohere(
            &format!("http://{address}"),
            "must-not-be-sent".into(),
            "",
            "rank-model",
        )
        .unwrap()
    };
    assert!(MemoryRemote::new(paid()).preload_local_model().is_none());

    let remote = MemoryRemote::new(paid().with_local_embedding(&address, "fixture").unwrap());
    let worker = remote.preload_local_model().unwrap();
    let (stream, data) = accept_memory_json(&listener, "/api/embed", None);
    assert_eq!(
        data,
        json!({
            "model":"fixture", "input":["Mot memory embedding warm-up"],
            "truncate":false, "keep_alive":"5m"
        })
    );
    // The wire response is withheld while a real recall obtains the permit.
    let recall = remote.start("private-namespace", &|| true).unwrap();
    assert_eq!(remote.local_cache_documents(), 0);
    respond(stream, json!({"embeddings":[[1,0]]}));
    assert!(worker.join().unwrap());
    assert_eq!(remote.local_cache_documents(), 0);
    drop(recall);
}

#[test]
fn memory_local_preload_rejects_malformed_vectors_and_leaves_recall_available() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let remote = MemoryRemote::new(
        MemorySearchConfig::default()
            .with_local_embedding(&listener.local_addr().unwrap().to_string(), "fixture")
            .unwrap(),
    );
    for bad_response in [
        json!({"embeddings":[]}),
        json!({"embeddings":[[0,0]]}),
        json!({"embeddings":[[1,0],[0,1]]}),
    ] {
        let worker = remote.preload_local_model().unwrap();
        let (stream, _) = accept_memory_json(&listener, "/api/embed", None);
        respond(stream, bad_response);
        assert!(!worker.join().unwrap());
        assert!(remote.start("game", &|| true).is_some());
        assert_eq!(remote.local_cache_documents(), 0);
    }
}

#[test]
fn memory_local_cache_reuses_only_current_namespace_and_clear_discards_it() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let cfg = MemorySearchConfig::default()
        .with_local_embedding(&listener.local_addr().unwrap().to_string(), "fixture")
        .unwrap();
    let remote = MemoryRemote::new(cfg);
    let wire = std::thread::spawn(move || {
        for expected_docs in [
            Some(QUERY),
            None,
            Some("changed"),
            Some("changed"),
            Some("changed"),
        ] {
            let (stream, data) = accept_memory_json(&listener, "/api/embed", None);
            assert_eq!(data["model"], "fixture");
            let input = data["input"].as_array().unwrap();
            assert_eq!(input.len(), 1);
            assert!(input[0].as_str().unwrap().ends_with(QUERY));
            respond(stream, json!({"embeddings":[[1,0]]}));
            if let Some(new_text) = expected_docs {
                let (stream, data) = accept_memory_json(&listener, "/api/embed", None);
                let input = data["input"].as_array().unwrap();
                assert!(input.iter().any(|text| text == new_text));
                let vectors: Vec<_> = input
                    .iter()
                    .map(|text| if text == SEMANTIC { [1, 0] } else { [0, 1] })
                    .collect();
                respond(stream, json!({"embeddings":vectors}));
            }
        }
    });
    let mut records: Vec<_> = std::iter::once(SEMANTIC.to_owned())
        .chain(std::iter::once(QUERY.to_owned()))
        .chain((0..7).map(|i| format!("distractor {i}")))
        .collect();
    let run = |ns: &str, records: &[String]| {
        let attempt = remote.start(ns, &|| true).unwrap();
        assert_eq!(attempt.vector_rank(QUERY, records), [0]);
    };
    run("player-a", &records);
    run("player-a", &records);
    records[1] = "changed".into();
    run("player-a", &records);
    run("player-b", &records);
    let invalidated = remote.start("player-b", &|| true).unwrap();
    remote.clear_local_cache();
    assert!(invalidated.vector_rank(QUERY, &records).is_empty());
    drop(invalidated);
    run("player-b", &records);
    wire.join().unwrap();
}

fn respond(mut stream: TcpStream, value: Value) {
    let text = value.to_string();
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    ).unwrap();
}

#[test]
fn memory_hybrid_paid_rerank_changes_selection_but_invalid_response_falls_back() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let cfg = MemorySearchConfig::cohere(
        &format!("http://{}", listener.local_addr().unwrap()),
        "fixture-memory-key".into(),
        "",
        "fixture-rerank",
    )
    .unwrap();
    let remote = MemoryRemote::new(cfg);
    let wire = std::thread::spawn(move || {
        let (stream, data) = accept_json(&listener, "/v2/rerank");
        let docs = data["documents"].as_array().unwrap();
        let target = docs.iter().position(|v| v == "gate evidence 12").unwrap();
        let ranks = std::iter::once(target).chain((0..docs.len()).filter(|&i| i != target));
        respond(
            stream,
            json!({"results":ranks.map(|i| json!({
            "index":i, "relevance_score": if i == target { 1.0 } else { 0.5 }
        })).collect::<Vec<_>>()}),
        );
        let (stream, _) = accept_json(&listener, "/v2/rerank");
        respond(
            stream,
            json!({"results":[{"index":999,"relevance_score":1}]}),
        );
    });
    let records: Vec<_> = (0..40).map(|i| format!("gate evidence {i}")).collect();
    let target = "gate evidence 12".to_string();
    let baseline = memory_recall::select_hybrid(records.clone(), "gate", "", None);
    assert!(!baseline.contains(&target));
    let run = |records| {
        let attempt = remote.start("test", &|| true).unwrap();
        memory_recall::select_hybrid(records, "gate", "", Some(&attempt))
    };
    let ranked = run(records.clone());
    assert!(ranked.contains(&target));
    assert_eq!(ranked.len(), baseline.len());
    assert_eq!(run(records), baseline);
    wire.join().unwrap();
}

#[test]
fn memory_hybrid_repeated_sightings_do_not_hide_distinct_facts_from_rerank() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let cfg = MemorySearchConfig::cohere(
        &format!("http://{}", listener.local_addr().unwrap()),
        "fixture-memory-key".into(),
        "",
        "fixture-rerank",
    )
    .unwrap();
    let observation = |rev, timeline: &str, gate_number, detail: &str| {
        json!({"rev":rev,"timeline":timeline,"seen":{"gate":{"gate_number":gate_number,"detail":detail}}})
            .to_string()
    };
    let target = observation(
        1,
        "hall",
        1,
        "gate still locked when the copper pin is missing",
    );
    let repeated = "gate gate gate open";
    let different_timeline = observation(2, "annex", 1, repeated);
    let mut records = vec![target.clone(), different_timeline.clone()];
    records.extend((3..24).map(|i| observation(i, "hall", i, repeated)));
    records.extend((24..70).map(|i| observation(i, "hall", 1, repeated)));
    let latest = records.last().unwrap().clone();

    let (wanted, current) = (target.clone(), latest.clone());
    let wire = std::thread::spawn(move || {
        let (stream, data) = accept_json(&listener, "/v2/rerank");
        let docs = data["documents"].as_array().unwrap();
        let hit = docs.iter().position(|v| v == &wanted);
        let indices: Vec<_> = hit
            .into_iter()
            .chain((0..docs.len()).filter(|&i| Some(i) != hit))
            .map(|index| json!({"index":index,"relevance_score":0.9}))
            .collect();
        let proof = (
            docs.len(),
            hit.is_some(),
            docs.iter().any(|v| v == &different_timeline),
            docs.iter().any(|v| v == &current),
        );
        respond(stream, json!({"results":indices}));
        proof
    });
    let remote = MemoryRemote::new(cfg);
    let attempt = remote.start("test", &|| true).unwrap();
    let ranked = memory_recall::select_hybrid(records, "gate", "", Some(&attempt));
    let proof = wire.join().unwrap();
    eprintln!(
        "MEMORY_RERANK_PRESSURE docs={} target_in_shortlist={} target_in_output={}",
        proof.0,
        proof.1,
        ranked.contains(&target)
    );
    assert_eq!(proof, (24, true, true, true));
    assert!(ranked.contains(&target));
    assert!(ranked.contains(&latest));
}

#[test]
fn memory_hybrid_cancelled_remote_stops_before_sending_memory_documents() {
    use std::sync::atomic::AtomicBool;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let cfg = MemorySearchConfig::cohere(
        &format!("http://{}", listener.local_addr().unwrap()),
        "fixture-memory-key".into(),
        "fixture-embed",
        "fixture-rerank",
    )
    .unwrap();
    let live = Arc::new(AtomicBool::new(true));
    let remote = MemoryRemote::new(cfg);
    let flag = Arc::clone(&live);
    let wire = std::thread::spawn(move || {
        let (stream, _) = accept_json(&listener, "/v2/embed");
        flag.store(false, Ordering::SeqCst);
        respond(stream, json!({"embeddings":{"float":[[1,0]]}}));
        listener
    });
    let records: Vec<_> = (0..40).map(|i| format!("gate evidence {i}")).collect();
    let baseline = memory_recall::select_hybrid(records.clone(), "gate", "", None);
    let check_live = || live.load(Ordering::SeqCst);
    let attempt = remote.start("test", &check_live).unwrap();
    assert!(remote.start("test", &check_live).is_none());
    assert_eq!(
        memory_recall::select_hybrid(records, "gate", "", Some(&attempt)),
        baseline
    );
    assert!(
        matches!(wire.join().unwrap().accept(), Err(e) if e.kind() == io::ErrorKind::WouldBlock)
    );
}

#[test]
fn memory_hybrid_explicit_goal_sends_only_authorized_data_to_remote_then_planner() {
    let planner = TcpListener::bind("127.0.0.1:0").unwrap();
    planner.set_nonblocking(true).unwrap();
    let remote = TcpListener::bind("127.0.0.1:0").unwrap();
    remote.set_nonblocking(true).unwrap();
    let cfg = MemorySearchConfig::cohere(
        &format!("http://{}", remote.local_addr().unwrap()),
        "fixture-memory-key".into(),
        "fixture-embed",
        "fixture-rerank",
    )
    .unwrap();
    let (service, session) = fixture_with_memory(&planner, cfg);
    let ns = session.lock().unwrap().namespace.clone();
    let seed = |namespace: &str, epoch, tag: &str, text: &str| {
        service
            .store
            .append_memory_with_id(
                namespace, "tenant", "player", "slot", epoch, tag, "passive", text,
            )
            .unwrap();
    };
    seed(&ns, 2, "", SEMANTIC);
    seed(&ns, 2, "", "封印提示");
    seed(&ns, 1, "forbidden", "DO_NOT_SHARE_TIMELINE");
    seed("unrelated-player", 2, "", "DO_NOT_SHARE_NAMESPACE");
    for i in 0..40 {
        seed(&ns, 2, "", &format!("weather report {i}"));
    }
    let wire = std::thread::spawn(move || {
        let (stream, data) = accept_json(&remote, "/v2/embed");
        assert_eq!(data["input_type"], "search_query");
        assert_eq!(data["texts"], json!([QUERY]));
        respond(stream, json!({"embeddings":{"float":[[1,0]]}}));
        let (stream, data) = accept_json(&remote, "/v2/embed");
        assert_eq!(data["input_type"], "search_document");
        let texts = data["texts"].as_array().unwrap();
        assert_eq!(texts.len(), 42);
        assert!(!data.to_string().contains("DO_NOT_SHARE"));
        respond(
            stream,
            json!({"embeddings":{"float":texts.iter().map(|text| {
            if text == SEMANTIC { [1, 0] } else { [0, 1] }
        }).collect::<Vec<_>>()}}),
        );
        let (stream, data) = accept_json(&remote, "/v2/rerank");
        assert_eq!(data["query"], QUERY);
        assert_eq!(data["top_n"], 2);
        let texts = data["documents"].as_array().unwrap();
        assert!(texts.contains(&json!(SEMANTIC)));
        assert!(!data.to_string().contains("DO_NOT_SHARE"));
        respond(
            stream,
            json!({"results":[{"index":1,"relevance_score":0.98},
                                          {"index":0,"relevance_score":0.93}]}),
        );
        remote
    });
    let mut current = context(7, 0);
    current["player_command"] = json!(QUERY);
    current["state_brief"] = json!({"private_to_remote_search":"DO_NOT_SHARE_PROJECTION"});
    current["matched_cold_slices"] = json!({"private":"DO_NOT_SHARE_COLD"});
    push_context(&service, "explicit", current);
    let (stream, _, payload) = accept_request(&planner);
    let recalled = &payload["recalled_memories"];
    assert!(recalled.as_array().unwrap().contains(&json!(SEMANTIC)));
    assert!(!recalled.to_string().contains("DO_NOT_SHARE"));
    finish_plan(
        stream,
        r#"{"steps":[],"reply_text":null,"goal_status":"completed"}"#,
    );
    let remote = wire.join().unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while session.lock().unwrap().active_goals_in_flight != 0 {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(matches!(remote.accept(), Err(e) if e.kind() == io::ErrorKind::WouldBlock));
}
