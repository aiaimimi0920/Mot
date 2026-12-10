//! Does a request that bypasses the Provider's permit still block the model?
use super::*;
use std::{sync::mpsc, thread};

#[test]
#[ignore = "requires a local Ollama Qwen model; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_semantic_idle_preencode_measures_real_model_contention() {
    let address: std::net::SocketAddrV4 = std::env::var("MOT_EVAL_OLLAMA_ADDRESS")
        .expect("MOT_EVAL_OLLAMA_ADDRESS not set")
        .parse()
        .unwrap();
    assert!(address.ip().is_loopback() && address.port() != 0);
    let origin = format!("http://{address}");
    let agent = || {
        ureq::AgentBuilder::new()
            .redirects(0)
            .try_proxy_from_env(false)
            .build()
    };
    let front = agent();
    let back = agent();
    let pool = archive_pool();
    let mut order: Vec<_> = diverse_first(age_stratified(&pool))
        .take(VECTOR_INPUT_LIMIT)
        .collect();
    prioritize_cold_batches(&mut order);
    let query = format!("{QUERY_INSTRUCTION}{}", QUERIES[3].1);
    let input = std::slice::from_ref(&query);
    embed(&front, &origin, input);
    for batch in [1, 4, 12] {
        let mut alone = Vec::new();
        let mut concurrent = Vec::new();
        let mut back_left = Vec::new();
        for pass in 0..8 {
            let start_at = order.len() - batch - pass;
            let documents: Vec<_> = order[start_at..start_at + batch]
                .iter()
                .map(|&text| text.to_owned())
                .collect();
            for overlap in [pass % 2 == 0, pass % 2 != 0] {
                if !overlap {
                    let start = Instant::now();
                    embed(&front, &origin, input);
                    alone.push(start.elapsed().as_millis());
                    continue;
                }
                thread::scope(|scope| {
                    let (send, receive) = mpsc::sync_channel(0);
                    let documents = &documents;
                    let back = &back;
                    let origin = &origin;
                    let worker = scope.spawn(move || {
                        send.send(()).unwrap();
                        embed(back, origin, documents);
                        Instant::now()
                    });
                    receive.recv().unwrap();
                    // Offset the query so a document request can already be in progress.
                    thread::sleep(Duration::from_millis(10));
                    let start = Instant::now();
                    embed(&front, origin, input);
                    let stop = Instant::now();
                    let back_done = worker.join().unwrap();
                    if back_done > start {
                        concurrent.push(stop.duration_since(start).as_millis());
                        back_left.push(back_done.duration_since(start).as_millis());
                    }
                });
            }
        }
        eprintln!(
            "IDLE_PREENCODE_OVERLAP batch={batch} alone_ms={alone:?} overlap_ms={concurrent:?} back_remaining_ms={back_left:?}"
        );
        assert!(
            !concurrent.is_empty(),
            "no overlapping requests for {batch}"
        );
    }
}
