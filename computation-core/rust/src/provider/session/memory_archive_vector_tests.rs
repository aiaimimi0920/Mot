use super::super::reaction_tests::fixture;
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

const OLD: &str = "azure latch requires the copper rod";
const OTHER_OLD: &str = "jade talisman records ancient merchants";
const HOT: &str = "use the brass pin on the lock";

#[test]
fn memory_local_vectors_find_old_authorized_evidence_on_first_turn_despite_a_batch_failure() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let cfg = MemorySearchConfig::default()
        .with_local_embedding(&listener.local_addr().unwrap().to_string(), "fixture")
        .unwrap();
    let remote = MemoryRemote::new(cfg);
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let add = |epoch, tag, text: &str| {
        service
            .store
            .append_memory_for_epoch_and_timeline(&ns, "t", "p", "s", epoch, tag, "note", text)
            .unwrap();
    };
    add(1, "concealed", "never send this forbidden document");
    for i in 1..120 {
        // Put both archived discoveries away from the endpoints of quarters.
        // The first successful batch must cover a topic, not just an age edge.
        if i == 18 {
            add(1, "archive", OLD);
        }
        if i == 20 {
            add(1, "archive", OTHER_OLD);
        }
        if i == 29 {
            add(2, "", HOT);
        }
        add(2, "", &format!("weather observation number {i}"));
    }

    let mut ctx = context(150, 0);
    ctx["allowed_timeline_tags"] = json!(["archive"]);
    let wire = std::thread::spawn(move || {
        let mut received = Vec::new();
        for batches in [&[12, 12][..], &[12; 8], &[12, 2], &[], &[2]] {
            let (stream, data) = accept_memory_json(&listener, "/api/embed", None);
            assert!(data["input"][0].as_str().unwrap().ends_with(QUERY));
            respond(stream, json!({"embeddings":[[1,0]]}));
            let mut docs = Vec::new();
            for (batch_index, &size) in batches.iter().enumerate() {
                let (stream, data) = accept_memory_json(&listener, "/api/embed", None);
                let batch: Vec<_> = data["input"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap())
                    .collect();
                assert_eq!(batch.len(), size);
                assert!(!batch.iter().any(|text| text.contains("forbidden")));
                let vectors: Vec<_> = batch
                    .iter()
                    .map(|text| {
                        if text.contains(OLD) {
                            [1.0, 0.0]
                        } else if *text == HOT {
                            [0.8, 0.6]
                        } else {
                            [0.0, 1.0]
                        }
                    })
                    .collect();
                let fail_once = received.is_empty() && batch_index == 1;
                respond(
                    stream,
                    if fail_once {
                        json!({"embeddings":[]})
                    } else {
                        json!({"embeddings":vectors})
                    },
                );
                docs.extend(batch.iter().map(|text| text.to_string()));
            }
            received.push(docs);
        }
        received
    });

    let run = |ctx: &Value| {
        let attempt = remote.start(&ns, &|| true).unwrap();
        service.compose_epoch_memories_ranked(
            &session,
            &ns,
            2,
            ctx,
            &[],
            &HashSet::new(),
            Some(QUERY),
            MemoryRanking::Remote(&attempt, None),
        )
    };
    let contains = |rows: &[String], target| rows.iter().any(|text| text.contains(target));
    let lexical_only =
        service.compose_epoch_memories(&session, &ns, 2, &ctx, &[], &HashSet::new(), Some(QUERY));
    assert!(!contains(&lexical_only, OLD));
    let cold = run(&ctx);
    let warming = run(&ctx);
    let recovered = run(&ctx);
    let mut revoked_ctx = ctx.clone();
    revoked_ctx["allowed_timeline_tags"] = json!([]);
    let revoked = run(&revoked_ctx);
    let reauthorized = run(&ctx);

    assert!(contains(&cold, OLD) && contains(&cold, HOT));
    assert!(contains(&warming, OLD) && contains(&warming, HOT));
    assert!(contains(&recovered, OLD) && contains(&recovered, HOT));
    assert!(!contains(&revoked, OLD) && contains(&revoked, HOT));
    assert!(contains(&reauthorized, OLD));
    let docs = wire.join().unwrap();
    assert_eq!(
        docs.iter().map(Vec::len).collect::<Vec<_>>(),
        [24, 96, 14, 0, 2]
    );
    assert!(contains(&docs[0], OLD) && contains(&docs[4], OLD));
    assert!(!contains(&docs[1], OLD) && !contains(&docs[2], OLD));
}

#[test]
fn memory_paid_embedding_keeps_96_document_bound_and_full_pool_index_mapping() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let cfg = MemorySearchConfig::cohere(
        &format!("http://{}", listener.local_addr().unwrap()),
        "fixture-memory-key".into(),
        "fixture-embed",
        "",
    )
    .unwrap();
    let remote = MemoryRemote::new(cfg);
    let wire = std::thread::spawn(move || {
        let (stream, query) = accept_json(&listener, "/v2/embed");
        assert_eq!(query["input_type"], "search_query");
        assert_eq!(query["texts"], json!([QUERY]));
        respond(stream, json!({"embeddings":{"float":[[1,0]]}}));

        let (stream, batch) = accept_json(&listener, "/v2/embed");
        assert_eq!(batch["input_type"], "search_document");
        let docs = batch["texts"].as_array().unwrap();
        assert_eq!(docs.len(), 96);
        assert_eq!(docs[0], "weather sample 34");
        assert_eq!(docs[95], "weather sample 129");
        let vectors = (0..96)
            .map(|i| if i == 0 { [1, 0] } else { [0, 1] })
            .collect::<Vec<_>>();
        respond(stream, json!({"embeddings":{"float":vectors}}));
    });
    let records: Vec<_> = (0..130).map(|i| format!("weather sample {i}")).collect();
    let attempt = remote.start("scope", &|| true).unwrap();
    assert_eq!(attempt.vector_rank(QUERY, &records), [34]);
    wire.join().unwrap();
}

#[test]
fn memory_local_vectors_do_not_cache_a_batch_that_returns_after_stop() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let cfg = MemorySearchConfig::default()
        .with_local_embedding(&listener.local_addr().unwrap().to_string(), "fixture")
        .unwrap();
    let remote = MemoryRemote::new(cfg);
    let live = AtomicBool::new(true);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let (stream, query) = accept_memory_json(&listener, "/api/embed", None);
            assert!(query["input"][0].as_str().unwrap().ends_with(QUERY));
            respond(stream, json!({"embeddings":[[1,0]]}));
            for i in 0..2 {
                let (stream, docs) = accept_memory_json(&listener, "/api/embed", None);
                assert_eq!(docs["input"].as_array().unwrap().len(), 12);
                if i == 1 {
                    live.store(false, Ordering::SeqCst);
                }
                respond(stream, json!({"embeddings": vec![[1,0]; 12]}));
            }
        });
        let is_live = || live.load(Ordering::SeqCst);
        let attempt = remote.start("scope", &is_live).unwrap();
        let rows: Vec<_> = (0..60).map(|i| format!("new evidence {i}")).collect();
        assert!(attempt.vector_rank(QUERY, &rows).is_empty());
        assert_eq!(remote.local_cache_documents(), 12);
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
    });
}

#[test]
fn memory_local_partial_rank_width_tracks_only_completed_authorized_batches() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let cfg = MemorySearchConfig::default()
        .with_local_embedding(&listener.local_addr().unwrap().to_string(), "fixture")
        .unwrap();
    let remote = MemoryRemote::new(cfg);
    let records: Vec<_> = (0..60)
        .map(|i| format!("eligible observation {i}"))
        .collect();
    let wire = std::thread::spawn(move || {
        for (batches, interrupted) in [(2, true), (1, true), (1, true), (1, false)] {
            let (stream, query) = accept_memory_json(&listener, "/api/embed", None);
            assert!(query["input"][0].as_str().unwrap().ends_with(QUERY));
            respond(stream, json!({"embeddings":[[1,0]]}));
            for _ in 0..batches {
                let (stream, data) = accept_memory_json(&listener, "/api/embed", None);
                assert_eq!(data["input"].as_array().unwrap().len(), 12);
                respond(stream, json!({"embeddings":vec![[1,0]; 12]}));
            }
            if interrupted {
                let (stream, data) = accept_memory_json(&listener, "/api/embed", None);
                assert_eq!(data["input"].as_array().unwrap().len(), 12);
                respond(stream, json!({"embeddings":[]}));
            }
        }
    });
    for (covered, width) in [(24, 8), (36, 8), (48, 16), (60, 24)] {
        let attempt = remote.start("scope", &|| true).unwrap();
        let ranked = attempt.vector_rank(QUERY, &records);
        assert_eq!(remote.local_cache_documents(), covered);
        assert_eq!(ranked.len(), width);
        assert!(ranked.iter().all(|&index| index < records.len()));
    }
    wire.join().unwrap();
}

#[test]
fn memory_local_cold_wire_advances_distinct_templates_before_failed_batch() {
    use crate::provider::memory_remote::{age_stratified, diverse_first};

    let ages: Vec<_> = (0..120).map(|i| i.to_string()).collect();
    let mut records: Vec<_> = (0..120)
        .map(|i| format!("temperature sample {i}"))
        .collect();
    for (index, letter) in age_stratified(&ages).skip(70).zip('A'..='T') {
        records[index.parse::<usize>().unwrap()] = format!("locked cabinet {letter}");
    }
    let baseline: Vec<_> = diverse_first(age_stratified(&records)).take(12).collect();
    assert!(!baseline.contains(&"locked cabinet I"));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let cfg = MemorySearchConfig::default()
        .with_local_embedding(&listener.local_addr().unwrap().to_string(), "fixture")
        .unwrap();
    let remote = MemoryRemote::new(cfg);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let (stream, _) = accept_memory_json(&listener, "/api/embed", None);
            respond(stream, json!({"embeddings":[[1,0]]}));
            let (stream, data) = accept_memory_json(&listener, "/api/embed", None);
            let input = data["input"].as_array().unwrap();
            assert_eq!(input.len(), 12);
            assert_eq!(input[3], "locked cabinet I");
            assert_eq!(input[7], "locked cabinet J");
            let vectors: Vec<_> = input
                .iter()
                .map(|record| {
                    if record == "locked cabinet I" {
                        [1, 0]
                    } else {
                        [0, 1]
                    }
                })
                .collect();
            respond(stream, json!({"embeddings":vectors}));
            let (stream, data) = accept_memory_json(&listener, "/api/embed", None);
            assert_eq!(data["input"].as_array().unwrap().len(), 12);
            respond(stream, json!({"embeddings":[]}));
        });
        let attempt = remote.start("scope", &|| true).unwrap();
        let rank = attempt.vector_rank("Where was it stored?", &records);
        assert_eq!(remote.local_cache_documents(), 12);
        assert_eq!(records[rank[0]], "locked cabinet I");
    });
}

// Start at recall admission, not after the first HTTP response. Relative sleeps
// after each accept compound the loopback polling and OS timer jitter across
// batches. The real client deadline still applies to every request.
fn wait_for_batch(arrival: &mut Instant, ms: u64) {
    *arrival += Duration::from_millis(ms);
    std::thread::sleep(arrival.saturating_duration_since(Instant::now()));
}

#[test]
fn memory_local_timed_wire_commits_a_prefix_that_fits_the_deadline() {
    use crate::provider::memory_remote::{age_stratified, diverse_first};

    let records: Vec<_> = (0..96).map(|i| format!("temperature sample {i}")).collect();
    let target = diverse_first(age_stratified(&records)).nth(84).unwrap();
    for fixed in [true, false] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut cfg = MemorySearchConfig::default()
            .with_local_embedding(&listener.local_addr().unwrap().to_string(), "fixture")
            .unwrap();
        if fixed {
            cfg = cfg.with_fixed_local_batches();
        }
        let remote = MemoryRemote::new(cfg);
        let attempt = remote.start("scope", &|| true).unwrap();
        let start = Instant::now();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let (stream, _) = accept_memory_json(&listener, "/api/embed", None);
                respond(stream, json!({"embeddings":[[1,0]]}));
                let mut arrival = start;
                for i in 0..7 {
                    let (stream, data) = accept_memory_json(&listener, "/api/embed", None);
                    assert_eq!(data["input"].as_array().unwrap().len(), 12);
                    wait_for_batch(&mut arrival, if i < 5 { 135 } else { 355 });
                    respond(stream, json!({"embeddings":vec![[0,1]; 12]}));
                }
                let (stream, data) = accept_memory_json(&listener, "/api/embed", None);
                let docs = data["input"].as_array().unwrap();
                assert_eq!(docs[0], target);
                if fixed {
                    assert_eq!(docs.len(), 12);
                    wait_for_batch(&mut arrival, 330);
                    drop(stream);
                } else {
                    assert!(matches!(docs.len(), 4 | 6 | 8));
                    wait_for_batch(&mut arrival, 130);
                    let rows: Vec<_> = docs
                        .iter()
                        .map(|d| if d == target { [1, 0] } else { [0, 1] })
                        .collect();
                    respond(stream, json!({"embeddings": rows}));
                    let (stream, _) = accept_memory_json(&listener, "/api/embed", None);
                    respond(stream, json!({"embeddings":[]}));
                }
            });
            let ranked = attempt.vector_rank("What was the reading?", &records);
            if fixed {
                assert_eq!(remote.local_cache_documents(), 84);
                assert!(!ranked.iter().any(|&i| records[i] == target));
            } else {
                assert!(remote.local_cache_documents() >= 88);
                assert_eq!(records[ranked[0]], target);
            }
        });
    }
}

#[test]
fn memory_local_frontier_wire_only_offers_one_separated_late_hit() {
    use crate::provider::memory_remote::{
        age_stratified, diverse_first, frontier_probe, prioritize_cold_batches,
    };

    let records: Vec<_> = (0..96)
        .map(|i| format!("日志标记{}", char::from_u32(0x4e00 + i).unwrap()))
        .collect();
    let mut queue: Vec<_> = diverse_first(age_stratified(&records)).collect();
    prioritize_cold_batches(&mut queue);
    let probe = frontier_probe(&queue);
    let target = probe[0];
    let query = "Where did we leave the access pass?";
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let remote = MemoryRemote::new(
        MemorySearchConfig::default()
            .with_local_embedding(&listener.local_addr().unwrap().to_string(), "fixture")
            .unwrap(),
    );
    let attempt = remote.start("scope", &|| true).unwrap();
    let start = Instant::now();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let (stream, _) = accept_memory_json(&listener, "/api/embed", None);
            respond(stream, json!({"embeddings":[[1,0]]}));
            let mut arrival = start;
            for (batch, ms) in queue[..72].chunks(12).zip([150, 150, 150, 150, 270, 515]) {
                let (stream, data) = accept_memory_json(&listener, "/api/embed", None);
                assert_eq!(data["input"], json!(batch));
                // Leave several recent records out of the vector lane so that
                // the test can exercise the spare-recency-slot safety gate.
                let rows: Vec<_> = batch
                    .iter()
                    .map(|text| {
                        if records[88..].iter().any(|r| r.as_str() == *text) {
                            [0, 1]
                        } else {
                            [1, 2]
                        }
                    })
                    .collect();
                wait_for_batch(&mut arrival, ms);
                respond(stream, json!({"embeddings":rows}));
            }
            let (stream, data) = accept_memory_json(&listener, "/api/embed", None);
            assert_eq!(data["input"], json!(probe));
            let rows: Vec<_> = probe
                .iter()
                .map(|&text| if text == target { [1, 0] } else { [0, 1] })
                .collect();
            respond(stream, json!({"embeddings": rows}));
        });
        let mut captured = memory_recall::GoalRanks::default();
        let selected = memory_recall::select_ranked(
            records.clone(),
            query,
            "",
            memory_recall::Ranking::Remote(&attempt, Some(&mut captured)),
        );
        assert_eq!(remote.local_cache_documents(), 72 + probe.len());
        assert!(selected.iter().any(|text| text == target));
        let authorized = records
            .iter()
            .filter(|text| text.as_str() != target)
            .cloned()
            .collect();
        let replayed = memory_recall::select_ranked(
            authorized,
            query,
            "",
            memory_recall::Ranking::Continue(&captured),
        );
        assert!(!replayed.iter().any(|text| text == target));
    });
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}
