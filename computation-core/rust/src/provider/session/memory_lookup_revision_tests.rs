use super::super::super::reaction_tests::{context, fixture};
use super::super::{select, select_with_rankers};
use serde_json::json;
use std::net::TcpListener;

fn gauge(rev: usize, id: usize, value: usize) -> String {
    let position = match id {
        2 => "left",
        7 => "center",
        1 => "right",
        _ => unreachable!(),
    };
    json!({"rev":rev, "timeline":"lab", "seen":{"instruments":{
        "gauges":[{"gauge_number":id,"label":format!("{id}号仪表"),"position":position,"reading":value}]
    }}}).to_string()
}

fn stable(n: usize) -> Vec<String> {
    (0..n)
        .map(|i| {
            let id = [2, 7, 1][i % 3];
            gauge(i + 1, id, id * 3)
        })
        .collect()
}

fn originals(rows: &[String], indices: &[usize]) -> Vec<String> {
    indices.iter().map(|&i| rows[i].clone()).collect()
}

#[test]
fn memory_value_pair_keeps_both_latest_readings_under_rank_and_byte_pressure() {
    for padding in [0, 1500] {
        let mut rows = vec![gauge(1, 2, 17), gauge(2, 2, 19), gauge(3, 7, 999)];
        rows.extend((4..=96).map(|rev| gauge(rev, 1, rev)));
        for row in &mut rows {
            *row = row.replace(
                "\"reading\":",
                &format!("\"note\":\"{}\",\"reading\":", "x".repeat(padding)),
            );
        }
        let query = "左边和右边的读数分别是多少？";
        for result in [
            select(rows.clone(), Some(query)),
            select_with_rankers(
                rows.clone(),
                query,
                "",
                |pool| (0..pool.len()).rev().collect(),
                |_, ranked| ranked.sort_unstable_by(|a, b| b.cmp(a)),
            ),
        ] {
            assert!(
                result.contains(&rows[1]),
                "lost left update, padding={padding}"
            );
            assert_eq!(result.last(), rows.last());
            assert!(!result.contains(&rows[2]));
            assert!(
                result.len() <= 24 && result.iter().map(String::len).sum::<usize>() <= 12 * 1024
            );
        }
    }
}

#[test]
fn memory_value_bounded_pair_comparisons_and_answer_constraints() {
    let rows = stable(18);
    for (query, indices) in [
        ("左边仪表和七号仪表的读数相差多少？", [0, 1, 15, 16]),
        ("右边和中间的温度差多少？只答数字。", [1, 2, 16, 17]),
        ("两边的都多少钱？不要用别的房间的", [0, 2, 15, 17]),
        (
            "二号与一号的读数各是多少？不要操作，只答数字或未知。",
            [0, 2, 15, 17],
        ),
    ] {
        assert_eq!(
            select(rows.clone(), Some(query)),
            originals(&rows, &indices),
            "{query}"
        );
    }
    for query in [
        "二号与七号差多少？",
        "两侧的读数差了多少次？",
        "两侧的读数相差多少？再调整中间的",
        "两边的都多少钱？不要用别的房间的，改用中间的",
        "两边的读数各是多少？只答数字。然后操作",
        "二号和左侧的读数差多少？",
        "左边和右边的读数相差多少？中间呢？",
    ] {
        assert_eq!(select(rows.clone(), Some(query)), rows, "{query}");
    }
}

#[test]
fn memory_value_repeated_body_still_checks_each_revision_and_timeline() {
    let rows = stable(18);
    for change in [
        rows[3].replace("\"rev\":4", "\"rev\":2"),
        rows[3].replace("\"rev\":4", "\"rev\":04"),
        rows[3].replace("\"rev\":4", "\"rev\":18446744073709551616"),
        rows[3].replace("\"lab\"", "\"other\""),
    ] {
        let mut mixed = rows.clone();
        mixed[3] = change;
        assert_eq!(
            select(mixed.clone(), Some("两侧的读数差多少？只答数字。")),
            mixed
        );
    }
}

#[test]
fn memory_value_english_positions_bind_only_the_observed_object_type() {
    let rows = stable(18);
    for (query, indices) in [
        ("What did the leftmost gauge read?", [0, 15]),
        ("What's the reading on the middle gauge here?", [1, 16]),
        ("What was the pressure of the RIGHT gauge?", [2, 17]),
    ] {
        assert_eq!(
            select(rows.clone(), Some(query)),
            originals(&rows, &indices),
            "{query}"
        );
    }
    let goods: Vec<_> = rows
        .iter()
        .map(|row| {
            row.replace("gauge", "product")
                .replace("仪表", "商品")
                .replace("reading", "price")
        })
        .collect();
    assert_eq!(
        select(
            goods.clone(),
            Some("What did the rightmost product cost here?")
        ),
        originals(&goods, &[2, 17])
    );
}

#[test]
fn memory_value_english_incomplete_or_ambiguous_positions_do_not_narrow() {
    let rows = stable(18);
    for query in [
        "What did the leftmost meter read?",
        "What did the leftmost gauge read",
        "What did the leftmost gauge and right gauge read?",
        "What did the center gauge read last time?",
        "What is the value of the right gauge in the other room?",
        "What's the reading on the left gauge? Open the right one?",
        "What's the reading on the left gauge here and there?",
        "What is the count of the left gauge?",
        "What did the middle one read?",
        "What did the gauge on the left of the valve read?",
    ] {
        assert_eq!(select(rows.clone(), Some(query)), rows, "{query}");
    }
    for change in [
        rows[1].replace("center", "left"),
        rows[1].replace("gauge_number", "dial_number"),
        rows[1].replace("lab", "archive"),
    ] {
        let mut mixed = rows.clone();
        mixed[1] = change;
        assert_eq!(
            select(mixed.clone(), Some("What did the left gauge read?")),
            mixed
        );
    }
}

#[test]
fn memory_value_explicit_position_labels_require_the_displayed_object_type() {
    let rows = stable(18);
    for (query, indices) in [
        ("左边仪表的读数是多少？", &[0, 15][..]),
        ("中央的仪表显示多少？", &[1, 4, 7, 10, 13, 16]),
        ("右侧仪表和左侧仪表的读数分别是多少？", &[0, 2, 15, 17]),
        ("左边的仪表与七号仪表的读数哪个更高？", &[0, 1, 15, 16]),
    ] {
        assert_eq!(
            select(rows.clone(), Some(query)),
            originals(&rows, indices),
            "{query}"
        );
    }
    for query in [
        "左边的阀门的读数是多少？",
        "左侧仪表和右侧阀门的读数分别是多少？",
        "左边仪表和二号仪表的读数分别是多少？",
        "左边的仪表的读数出现过多少次？",
        "左边仪表的读数是多少？再打开右边的仪表",
        "左边另一个房间仪表的读数是多少？",
        "左边的仪表和右边的仪表的读数是多少？",
    ] {
        assert_eq!(select(rows.clone(), Some(query)), rows, "{query}");
    }
    for (i, change) in [
        (1, rows[1].replace("仪表", "阀门")),
        (2, rows[2].replace("1号仪表", "仪表")),
        (0, rows[0].replace("left", "right")),
        (1, rows[1].replace("lab", "archive")),
    ] {
        let mut mixed = rows.clone();
        mixed[i] = change;
        assert_eq!(select(mixed.clone(), Some("左边仪表的读数是多少？")), mixed);
    }
}

#[test]
fn memory_value_chinese_tens_require_an_exact_displayed_number() {
    let row = |rev, id, label: &str| {
        json!({"rev":rev, "timeline":"lab", "seen":{"lab":{"gauges":[{
            "gauge_number":id,"label":format!("{label}号仪表"),"reading":rev
        }]}}})
        .to_string()
    };
    let rows = vec![
        row(1, 10, "１０"),
        row(2, 12, "十二"),
        row(3, 20, "20"),
        row(4, 99, "九十九"),
    ];
    for (query, indices) in [
        ("第十号仪表的读数是多少？", &[0][..]),
        ("十二号和二十号的读数分别是多少？", &[1, 2]),
        ("九十九号的读数是多少？", &[3]),
    ] {
        assert_eq!(
            select(rows.clone(), Some(query)),
            originals(&rows, indices),
            "{query}"
        );
    }
    for number in [
        "十十",
        "十零",
        "零十",
        "一二",
        "十2",
        "二十零",
        "一百",
        "二十一",
    ] {
        assert_eq!(
            select(rows.clone(), Some(&format!("{number}号的读数是多少？"))),
            rows
        );
    }
    let mut conflict = rows.clone();
    conflict[2] = row(3, 20, "十二");
    assert_eq!(
        select(conflict.clone(), Some("十二号的读数是多少？")),
        conflict
    );
}

#[test]
fn memory_value_runs_keep_first_last_and_every_change_including_reversions() {
    let mut rows: Vec<_> = (0..60)
        .map(|i| gauge(i + 1, 7, if (20..40).contains(&i) { 42 } else { 17 }))
        .collect();
    rows[43] = rows[43].replace("\"reading\":17", "\"reading\":17,\"calibrated\":false");
    rows[47] = rows[47].replace("7号仪表", "7号仪表！");
    let expected = originals(&rows, &[0, 19, 20, 39, 40, 42, 43, 44, 46, 47, 48, 59]);
    assert_eq!(select(rows, Some("中间那个的读数是多少？")), expected);
}

#[test]
fn memory_value_explicit_pairs_only_keep_both_bound_objects_and_compare_all_keeps_every_id() {
    let rows = stable(96);
    for (query, indices) in [
        ("左边那个和右边那个的读数分别是多少？", &[0, 2, 93, 95][..]),
        ("第７号仪表与二号仪表的读数哪个更高？", &[0, 1, 93, 94]),
        ("两边的读数各是多少？", &[0, 2, 93, 95]),
        ("不要操作，告诉我左边和右边的旧读数", &[0, 2, 93, 95]),
        ("请只告诉我二号和七号的历史读数。", &[0, 1, 93, 94]),
        ("告诉我两边之前的读数？", &[0, 2, 93, 95]),
        ("哪个仪表读数最高？", &[0, 1, 2, 93, 94, 95]),
        ("中间那个的读数你之前看过吗？", &[1, 94]),
        ("七号仪表的读数是多少？", &[1, 94]),
    ] {
        assert_eq!(
            select(rows.clone(), Some(query)),
            originals(&rows, indices),
            "{query}"
        );
    }
}

#[test]
fn memory_value_unbound_comparisons_and_revision_questions_preserve_context() {
    let rows = stable(18);
    for query in [
        "二号和五号的读数分别是多少？",
        "二号和左边的读数分别是多少？",
        "二号和七号和一号的读数分别是多少？",
        "二号的读数出现过多少次？",
        "按顺序列出中间那个的每次读数是多少？",
        "它的读数是多少？",
        "左边和右边的读数分别是多少？然后打开中间的",
        "哪个仪表出现次数最高？",
        "左边和右边的读数总共是多少？",
        "打开中间的，告诉我左边和右边的旧读数",
        "不要操作，告诉我两边的旧读数，然后调高中间的",
        "告诉我左边和右边的历史读数变化",
        "告诉我二号和六号的旧读数",
        "告诉我左边的旧读数",
    ] {
        assert_eq!(select(rows.clone(), Some(query)), rows, "{query}");
    }
    for changed in [
        rows[1].replace("center", "left"),
        rows[1].replace("center", "top"),
        rows[1].replace("7号仪表", "2号仪表"),
        rows[1].replace("\"rev\":2", "\"rev\":1"),
        rows[1].replace("\"rev\":2", "\"rev\":99"),
        rows[1].replace("\"lab\"", "\"other\""),
        rows[1].replace("gauges", "switches"),
        String::from("plain context"),
    ] {
        let mut mixed = rows.clone();
        mixed[1] = changed;
        assert_eq!(
            select(mixed.clone(), Some("左边和右边的读数分别是多少？")),
            mixed
        );
    }
    let mut moved = rows.clone();
    moved[0] = moved[0].replace("left", "center");
    assert_eq!(select(moved.clone(), Some("两侧的读数各是多少？")), moved);
}

#[test]
fn memory_value_pair_ranks_latest_representatives_but_returns_original_endpoints() {
    let rows = stable(96);
    let representatives = originals(&rows, &[93, 95]);
    let result = select_with_rankers(
        rows.clone(),
        "两侧的读数各是多少？",
        "",
        |input| {
            assert_eq!(input, representatives);
            vec![1, 0]
        },
        |input, _| assert_eq!(input, representatives),
    );
    assert_eq!(result, originals(&rows, &[0, 2, 93, 95]));
}

#[test]
fn memory_value_pair_compacts_only_authorized_history_and_leaves_sqlite_intact() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let rows = stable(18);
    let write = |tag: &str, row: &str| {
        service
            .store
            .append_memory_with_id(&ns, "tenant", "player", "slot", 1, tag, "passive", row)
            .unwrap()
            .unwrap();
    };
    for row in &rows {
        write("lab", row);
    }
    write("hidden", &gauge(19, 1, 999));
    let query = "告诉我左边和右边的历史读数";
    let compose = |ctx: &serde_json::Value| {
        service.compose_epoch_memories(&session, &ns, 2, ctx, &[], &Default::default(), Some(query))
    };
    let mut ctx = context(7, 0);
    ctx["allowed_timeline_tags"] = json!(["lab"]);
    assert_eq!(compose(&ctx), originals(&rows, &[0, 2, 15, 17]));
    assert_eq!(
        service
            .store
            .recall_for_epoch_and_timelines(&ns, 2, &["lab".into()], 384),
        rows
    );
    ctx["allowed_timeline_tags"] = json!([]);
    assert!(compose(&ctx).is_empty());
}

#[test]
#[ignore = "manual paired release benchmark"]
fn perf_memory_repeated_lookup_384() {
    use std::hint::black_box;
    let rows = stable(384);
    let queries = [
        "七号仪表的读数是多少？",
        "左边和右边的读数分别是多少？",
        "哪个仪表读数最高？",
    ];
    for query in queries {
        let result = select(rows.clone(), Some(query));
        let bytes: usize = result.iter().map(String::len).sum();
        eprintln!(
            "LOOKUP_RESULT {query} records={} bytes={bytes}",
            result.len()
        );
        assert!(result.contains(&rows[383]) || result.contains(&rows[382]));
    }
    let mut i = 0;
    crate::provider::perf::measure("memory-repeated-lookup-384", 90, || {
        black_box(select(
            black_box(rows.clone()),
            Some(queries[i % queries.len()]),
        ));
        i += 1;
    });
}
