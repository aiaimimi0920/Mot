use super::super::reaction_tests::{context, fixture};
use super::*;
use serde_json::json;
use std::net::TcpListener;

#[test]
fn memory_recall_finds_old_english_and_chinese_clues_without_losing_recent_facts() {
    for (clue, query) in [
        ("the amber key opens the northern gate", "find amber key"),
        ("蓝色钥匙藏在北边石像下面", "寻找蓝色钥匙"),
    ] {
        let mut records = vec![clue.to_owned()];
        records.extend((0..40).map(|i| format!("weather observation {i}")));
        let baseline = select(records.clone(), None);
        assert!(!baseline.iter().any(|s| s == clue));
        let result = select(records, Some(query));
        assert!(result.iter().any(|s| s == clue));
        assert_eq!(result.len(), MAX_RECORDS);
        for i in 32..40 {
            assert!(result.contains(&format!("weather observation {i}")));
        }
    }
}

#[test]
fn memory_recall_unmatched_query_preserves_recency_and_newest_exact_duplicate() {
    let records: Vec<_> = (0..40).map(|i| format!("observation {i}")).collect();
    assert_eq!(select(records.clone(), Some("unmatched")), records[16..]);
    assert_eq!(
        select(vec!["same".into(), "middle".into(), "same".into()], None),
        ["middle", "same"]
    );
    assert!(select(Vec::new(), Some("query")).is_empty());
}

#[test]
fn memory_recall_repeated_passive_evidence_yields_ranked_slots_without_losing_revisions() {
    let observation = |rev, timeline, status| {
        json!({"rev": rev, "timeline": timeline, "seen": {"door": status}}).to_string()
    };
    let closed = observation(1, "hall", "closed");
    let elsewhere = observation(2, "courtyard", "open");
    let mut records = vec![closed.clone(), elsewhere.clone()];
    records.extend((3..43).map(|rev| observation(rev, "hall", "open")));

    let recent = select(records.clone(), None);
    assert_eq!(recent, records[records.len() - MAX_RECORDS..]);
    let selected = select(records.clone(), Some("door"));
    assert!(selected.contains(&closed));
    assert!(selected.contains(&elsewhere));
    for item in &records[records.len() - RECENT_RECORDS..] {
        assert!(selected.contains(item));
    }
    assert_eq!(selected.len(), MAX_RECORDS);
    assert_eq!(select(records[..4].to_vec(), Some("door")), records[..4]);
}

#[test]
fn memory_recall_repeated_recent_sightings_leave_slots_for_older_distinct_matches() {
    let seen_gate = |rev, gate_number, detail: &str| {
        json!({"rev":rev,"timeline":"hall","seen":{"gate":{"gate_number":gate_number,"detail":detail}}})
            .to_string()
    };
    let target = seen_gate(1, 1, "gate still locked when the copper pin is missing");
    let mut records = vec![target.clone()];
    records.extend((2..23).map(|id| seen_gate(id, id, "gate gate gate open")));
    records.extend((23..60).map(|rev| seen_gate(rev, 1, "gate gate gate open")));
    let latest = records.last().unwrap().clone();
    let selected = select(records, Some("gate"));
    eprintln!(
        "MEMORY_RECENT_PRESSURE target_in_output={} latest_in_output={}",
        selected.contains(&target),
        selected.contains(&latest),
    );
    assert!(selected.contains(&target));
    assert!(selected.contains(&latest));
    assert_eq!(selected.len(), MAX_RECORDS);
}

#[test]
fn memory_recall_bounds_input_work_and_preserves_whole_records() {
    assert!(tokens(&"蓝色".repeat(10000), 2048, 128).len() <= 128);
    let records: Vec<_> = (0..96)
        .map(|i| json!({"id":i,"fact":"测".repeat(500)}).to_string())
        .collect();
    let result = select(records, Some("事实"));
    assert!(!result.is_empty());
    assert!(result.len() <= MAX_RECORDS);
    assert!(result.iter().map(String::len).sum::<usize>() <= MAX_BYTES);
    for text in result {
        serde_json::from_str::<serde_json::Value>(&text).unwrap();
    }
    assert_eq!(
        select(vec!["small".into(), "x".repeat(MAX_BYTES + 1)], None),
        ["small"]
    );
}

#[test]
fn memory_recall_compose_ranks_only_authorized_candidates() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let write = |namespace: &str, epoch: u64, tag: &str, kind: &str, content: &str| {
        service
            .store
            .append_memory_with_id(
                namespace, "tenant", "player", "slot", epoch, tag, kind, content,
            )
            .unwrap()
            .unwrap()
    };
    let clue = "蓝色钥匙藏在北边石像下面";
    write(&ns, 2, "", "passive", clue);
    write(
        "other-namespace",
        2,
        "",
        "passive",
        "蓝色钥匙 forbidden namespace",
    );
    write(&ns, 1, "", "passive", "蓝色钥匙 forbidden epoch");
    write(&ns, 1, "hidden", "passive", "蓝色钥匙 forbidden timeline");
    write(&ns, 1, "visible", "passive", "蓝色钥匙 allowed timeline");
    let excluded = write(&ns, 2, "", "outcome", "蓝色钥匙 excluded current outcome");
    for i in 0..40 {
        write(&ns, 2, "", "passive", &format!("weather observation {i}"));
    }
    let mut ctx = context(7, 0);
    ctx["allowed_timeline_tags"] = json!(["visible"]);
    let exclusion = HashSet::from([excluded]);
    let baseline =
        service
            .store
            .recall_excluding_outcomes(&ns, 2, &["visible".into()], 24, Some(&exclusion));
    assert!(!baseline.iter().any(|s| s == clue));
    let result = service.compose_epoch_memories(
        &session,
        &ns,
        2,
        &ctx,
        &[],
        &exclusion,
        Some("寻找蓝色钥匙"),
    );
    assert!(result.iter().any(|s| s == clue));
    assert!(result.iter().any(|s| s.contains("allowed timeline")));
    assert!(!result
        .iter()
        .any(|s| s.contains("forbidden") || s.contains("excluded current")));
    assert_eq!(result.len(), MAX_RECORDS);
    assert!(result.contains(&"weather observation 39".into()));
}

#[test]
fn memory_recall_paired_quality_and_latency_report() {
    use std::hint::black_box;
    use std::time::Instant;

    let cases = [
        ("the amber key opens the northern gate", "amber key"),
        ("蓝色钥匙藏在北边石像下面", "寻找蓝色钥匙"),
        ("rescue beacon requires copper battery", "copper battery"),
        ("治疗药剂保存在南边营地箱子里", "寻找治疗药剂"),
    ];
    let mut baseline_hits = 0;
    let mut candidate_hits = 0;
    let mut baseline_us = Vec::new();
    let mut candidate_us = Vec::new();
    let mut baseline_bytes = 0;
    let mut candidate_bytes = 0;
    for (clue, query) in cases {
        let mut records = vec![clue.to_owned()];
        records.extend((1..96).map(|i| format!("weather observation {i}")));
        // Match the old selector: last 24 authorized records, oldest first.
        let baseline = || records[records.len() - MAX_RECORDS..].to_vec();
        let old = baseline();
        let new = select(records.clone(), Some(query));
        baseline_hits += usize::from(old.iter().any(|s| s == clue));
        candidate_hits += usize::from(new.iter().any(|s| s == clue));
        baseline_bytes += old.iter().map(String::len).sum::<usize>();
        candidate_bytes += new.iter().map(String::len).sum::<usize>();
        assert_eq!(new.len(), MAX_RECORDS);
        for recent in &records[records.len() - RECENT_RECORDS..] {
            assert!(new.contains(recent));
        }
        assert_eq!(select(records.clone(), Some("unmatchedtoken")), old);
        for _ in 0..10 {
            black_box(baseline());
            black_box(select(records.clone(), Some(query)));
        }
        // Alternating order avoids always measuring the same variant first.
        // This measures local selection including input ownership, not DB/LLM time.
        for round in 0..100 {
            for candidate in if round % 2 == 0 {
                [false, true]
            } else {
                [true, false]
            } {
                let started = Instant::now();
                if candidate {
                    black_box(select(black_box(records.clone()), Some(black_box(query))));
                    candidate_us.push(started.elapsed().as_secs_f64() * 1_000_000.0);
                } else {
                    black_box(baseline());
                    baseline_us.push(started.elapsed().as_secs_f64() * 1_000_000.0);
                }
            }
        }
    }
    assert_eq!(baseline_hits, 0);
    assert_eq!(candidate_hits, cases.len());
    baseline_us.sort_by(f64::total_cmp);
    candidate_us.sort_by(f64::total_cmp);
    let percentile = |samples: &[f64], pct: usize| samples[(samples.len() - 1) * pct / 100];
    eprintln!(
        "MEMORY_RECALL_AB cases={} candidates=96 output=24 baseline_hits={} candidate_hits={} baseline_bytes={} candidate_bytes={} samples={} baseline_p50_us={:.3} baseline_p95_us={:.3} candidate_p50_us={:.3} candidate_p95_us={:.3}",
        cases.len(), baseline_hits, candidate_hits, baseline_bytes, candidate_bytes,
        baseline_us.len(), percentile(&baseline_us, 50), percentile(&baseline_us, 95),
        percentile(&candidate_us, 50), percentile(&candidate_us, 95),
    );
}
