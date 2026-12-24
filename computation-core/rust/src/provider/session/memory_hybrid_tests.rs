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
        memory_graph::ranking_representatives(&[Some(&a), Some(&b), Some(&changed)]),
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

#[track_caller]
fn respond(mut stream: TcpStream, value: Value) {
    let text = value.to_string();
    // Send headers and the small JSON payload together. Formatting directly to
    // TcpStream can split one fixture response into several delayed writes.
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    );
    stream.write_all(response.as_bytes()).unwrap();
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

#[test]
fn lexical_streaming_matches_token_reference_across_multilingual_corpus() {
    let ref_lexical = |records: &[String], routes: &[HashSet<String>], clause_count: usize| {
        let terms: HashSet<_> = routes.iter().flatten().map(String::as_str).collect();
        if terms.is_empty() || records.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let docs: Vec<_> = records
            .iter()
            .map(|text| {
                let words = memory_rank::tokens(text, 4096, 512);
                let n = words.len();
                let mut counts = HashMap::new();
                for word in words {
                    if terms.contains(word.as_str()) {
                        *counts.entry(word).or_insert(0usize) += 1;
                    }
                }
                let mut counts: Vec<_> = counts.into_iter().collect();
                counts.sort_unstable_by(|a, b| a.0.cmp(&b.0));
                (n, counts)
            })
            .collect();
        let average =
            (docs.iter().map(|(n, _)| n).sum::<usize>() as f64 / docs.len() as f64).max(1.0);
        let mut frequencies = HashMap::new();
        for (_, words) in &docs {
            for (word, _) in words {
                *frequencies.entry(word.as_str()).or_insert(0usize) += 1;
            }
        }
        let mut anchors = Vec::new();
        let rankings: Vec<Vec<usize>> = routes
            .iter()
            .enumerate()
            .map(|(lane, terms)| {
                let mut ranked = Vec::new();
                let is_clause = (1..=clause_count).contains(&lane);
                let strong_at = 2.max(terms.len().div_ceil(2));
                for (index, (length, counts)) in docs.iter().enumerate() {
                    let mut matched = 0;
                    let score: f64 = counts
                        .iter()
                        .filter(|(term, _)| terms.contains(term))
                        .map(|(term, count)| {
                            matched += 1;
                            let df = frequencies[term.as_str()] as f64;
                            let idf = (1.0 + (docs.len() as f64 - df + 0.5) / (df + 0.5)).ln();
                            let tf = *count as f64;
                            idf * tf * 2.2 / (tf + 1.2 * (0.25 + 0.75 * *length as f64 / average))
                        })
                        .sum();
                    if score > 0.0 {
                        ranked.push((index, score, matched >= strong_at));
                    }
                }
                ranked.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
                if is_clause {
                    if let Some(&(anchor, _, _)) = ranked.iter().find(|row| row.2) {
                        if !anchors.contains(&anchor) {
                            anchors.push(anchor);
                        }
                    }
                }
                ranked.into_iter().map(|(index, _, _)| index).collect()
            })
            .collect();
        if anchors.len() < 2 {
            anchors.clear();
        }
        (rankings, anchors)
    };

    let mut records: Vec<String> = (0..128)
        .map(|i| {
            format!(
                "记录#{i}：琥珀舱门与白铜铃 seal_{}，北侧走廊 copper_latch UPPER_KEY_{} café_{} abc中文 状态={}，İstanbul Βήτα 𠀀𠀁。",
                i % 7,
                i % 5,
                i % 4,
                if i % 3 == 0 { "open" } else { "locked" }
            )
        })
        .collect();
    records.push(format!("{} tail_beyond_limit", "长文本_token ".repeat(420)));
    for (q, ref_state) in [
        (
            "先检查琥珀舱门与白铜铃；再核对 copper_latch，用它开门",
            "copper_latch seal_3",
        ),
        ("İstanbul Βήτα 𠀀𠀁 café_2 UPPER_KEY_3 abc中文", ""),
        ("长文本_token tail_beyond_limit", ""),
        ("不存在的词条 xyz_none", ""),
    ] {
        let routes = memory_rank::query_routes(q, ref_state);
        assert_eq!(
            memory_rank::lexical(&records, &routes.terms, routes.clause_count),
            ref_lexical(&records, &routes.terms, routes.clause_count),
            "query={q}"
        );
    }
}

#[test]
#[ignore = "manual paired release benchmark"]
fn perf_memory_hybrid_recall_384() {
    let mut candidates = Vec::with_capacity(384);
    for i in 0..384usize {
        let rec = match i % 6 {
            0 => json!({
                "rev": i + 1,
                "timeline": "main",
                "seen": {
                    "hall": {
                        "door_id": format!("gate_{}", i % 12),
                        "name": if i == 18 { "琥珀舱门" } else { "玄铁偏门" },
                        "note": format!("巡检记录 {i}：北侧走廊气压稳定，封条完好。")
                    }
                }
            })
            .to_string(),
            1 => json!({
                "rev": i + 1,
                "timeline": "main",
                "seen": {
                    "relic": {
                        "item_id": format!("bell_{}", i % 9),
                        "label": if i == 73 { "白铜铃" } else { "青铜铎" },
                        "detail": if i == 199 {
                            "copper latch linked to north corridor seal"
                        } else {
                            "ordinary resonance fixture in storage"
                        }
                    }
                }
            })
            .to_string(),
            2 => json!({"assistant_note": format!("第 {i} 轮阶段小结：玩家仍在探索大厅东翼机关与排水阀。")})
                .to_string(),
            _ => format!(
                "环境观测 #{i}：水位 {} 刻度，风向偏北，蒸汽管道阀门处于常规闭合位置，未见异常声响。",
                (i * 7) % 40
            ),
        };
        candidates.push(rec);
    }
    // Include realistic exact repeats so deduplication + representative narrowing are exercised too.
    candidates[300] = candidates[120].clone();
    candidates[350] = candidates[180].clone();

    let query = "先检查琥珀舱门与白铜铃的封印状态；再去北侧走廊核对 copper latch，用它打开通道";
    let ref_state = "azure conduit copper latch";
    let out = memory_recall::select_hybrid(candidates.clone(), query, ref_state, None);
    assert!(!out.is_empty() && out.len() <= 24);
    let selected: Vec<_> = out
        .iter()
        .map(|text| candidates.iter().rposition(|r| r == text).unwrap())
        .collect();
    assert_eq!(
        selected,
        [
            18, 73, 199, 306, 312, 318, 324, 330, 336, 342, 348, 350, 354, 360, 366, 372, 376, 377,
            378, 379, 380, 381, 382, 383
        ]
    );
    crate::provider::perf::measure("memory-hybrid-recall-384", 120, || {
        std::hint::black_box(memory_recall::select_hybrid(
            std::hint::black_box(candidates.clone()),
            std::hint::black_box(query),
            std::hint::black_box(ref_state),
            None,
        ));
    });
}
