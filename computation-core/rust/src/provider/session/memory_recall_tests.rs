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

#[test]
fn memory_recall_indexes_isolated_single_cjk_gauges_and_subsumes_progressive_assistant_notes() {
    // 1) Isolated 1-char CJK gauge names (`"阀"`, `"压"`, `"灯"`) surrounded by JSON quotes or punctuation
    //    must be lexically indexed without perturbing >=2-char CJK bigrams!
    assert_eq!(tokens("琥珀舱门", 2048, 64), ["琥珀", "珀舱", "舱门"]);
    assert_eq!(
        tokens(r#"{"阀":1,"压":9}"#, 2048, 64),
        ["阀", "1", "压", "9"]
    );
    let valve_clue = json!({"rev": 1, "seen": {"阀": 1, "压": 9}}).to_string();
    let mut records = vec![valve_clue.clone()];
    records.extend((2..60).map(|rev| {
        json!({"rev": rev, "seen": {"room": format!("sector_{rev}"), "status": "idle"}}).to_string()
    }));
    let hit = select(records, Some("刚才「阀」的「压」读数是多少？"));
    assert!(
        hit.contains(&valve_clue),
        "isolated 1-char CJK gauge observation missed by lexical recall"
    );

    // 2) Progressive cumulative `assistant_note` drafts under the 4-note mixed quota:
    //    older prefix summaries in the same timeline yield slots to distinct earlier notes,
    //    while numeric suffixes (`draft 1` vs `draft 10`) are never falsely subsumed.
    let distinct_old_note =
        json!({"assistant_note": "西侧蓄电池已充满备用", "timeline": "main"}).to_string();
    let draft_v1 = json!({"assistant_note": "东翼水阀已开启", "timeline": "main"}).to_string();
    let draft_v2 =
        json!({"assistant_note": "东翼水阀已开启，北廊压力恢复", "timeline": "main"}).to_string();
    let draft_v3 = json!({
        "assistant_note": "东翼水阀已开启，北廊压力恢复，主闸解锁",
        "timeline": "main"
    })
    .to_string();
    let other_note_a =
        json!({"assistant_note": "南塔信号灯保持常亮", "timeline": "main"}).to_string();
    let other_note_b =
        json!({"assistant_note": "地下排水渠水位稳定", "timeline": "main"}).to_string();
    let mut mixed = vec![distinct_old_note.clone()];
    mixed.extend((1..30).map(|rev| json!({"rev": rev, "seen": {"tick": rev}}).to_string()));
    mixed.extend([
        other_note_a.clone(),
        other_note_b.clone(),
        draft_v1.clone(),
        draft_v2.clone(),
        draft_v3.clone(),
    ]);
    let recalled = select(mixed, Some("西侧蓄电池与东翼水阀"));
    assert!(
        recalled.contains(&draft_v3),
        "newest superset note must remain"
    );
    assert!(
        recalled.contains(&distinct_old_note),
        "older distinct note was crowded out by superseded prefix drafts"
    );
    assert!(!recalled.contains(&draft_v1) && !recalled.contains(&draft_v2));
}

#[test]
fn memory_recall_keeps_similar_or_contradictory_notes_in_mixed_history() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let write = |kind, text: &str| {
        service
            .store
            .append_memory_with_id(&ns, "tenant", "player", "slot", 2, "main", kind, text)
            .unwrap();
    };
    write("passive", r#"{"rev":1,"seen":{"floor":2}}"#);
    let notes = [
        "北门已开",
        "东北门已开",
        "并非北门已开",
        "北门已开启自动模式",
    ];
    for note in notes {
        write("episodic", note);
    }
    let recalled = service.compose_epoch_memories(
        &session,
        &ns,
        2,
        &context(7, 0),
        &[],
        &HashSet::new(),
        Some("之前对北门有哪些说法？"),
    );
    let reports: Vec<_> = recalled
        .iter()
        .filter(|r| is_assistant_memory_note(r))
        .map(|r| serde_json::from_str::<serde_json::Value>(r).unwrap())
        .collect();
    assert_eq!(
        reports
            .iter()
            .map(|r| r["assistant_note"].as_str().unwrap())
            .collect::<Vec<_>>(),
        notes
    );
    assert!(reports.iter().all(|r| r["timeline"] == "main"));
    assert!(recalled.iter().any(|r| r.contains("floor")));
}

#[test]
fn memory_recall_only_collapses_cumulative_note_prefixes_at_clause_breaks() {
    let note =
        |s: &str, timeline: &str| json!({"assistant_note":s,"timeline":timeline}).to_string();
    for (short, long, timeline, collapse) in [
        ("gate open", "not gate open", "hall", false),
        (
            "gate open",
            "gate open only during inspection",
            "hall",
            false,
        ),
        ("valve_12", "valve_12_backup", "hall", false),
        ("draft 1", "draft 10", "hall", false),
        ("level 1", "level 1.5", "hall", false),
        ("gate open", "gate open; next check", "hall", true),
        ("北门已开", "北门已开，南门未开", "archive", false),
        ("北门已开", "北门已开\n南门未开", "hall", true),
    ] {
        let old = note(short, "hall");
        let new = note(long, timeline);
        let result = select(vec!["direct".into(), old.clone(), new.clone()], Some(short));
        assert!(result.contains(&new));
        assert_eq!(!result.contains(&old), collapse, "{short:?} vs {long:?}");
    }

    // A lexical match may visit the older, longer note first during fill.
    let earlier = note("gate open; bridge raised", "hall");
    let later = note("gate open", "hall");
    let mut rows = vec![earlier.clone(), later.clone()];
    rows.extend((0..10).map(|i| format!("weather {i}")));
    let result = select(rows, Some("bridge raised"));
    assert!(result.contains(&earlier) && result.contains(&later));
}
