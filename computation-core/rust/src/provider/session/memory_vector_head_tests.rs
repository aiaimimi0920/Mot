use super::*;

const HEAD: &str = "先把裂纹扳手交给工头，才会放下跳板。";
const QUERY: &str = "Which tool does the pier foreman need before lowering the gangway?";

fn history(head: &str) -> Vec<String> {
    std::iter::once(head.to_owned())
        .chain((0..40).map(|id| format!("The pier foreman logged gangway repairs in report {id}.")))
        .chain((0..8).map(|id| format!("西侧路灯巡检记录 {id}。")))
        .collect()
}

fn recall(records: &[String], width: usize, reranked: bool, protect: bool) -> Vec<String> {
    select_with_rankers_policy(
        records.to_vec(),
        QUERY,
        "",
        |_| (0..width).collect::<Vec<_>>(),
        |_, ranking| {
            assert!(ranking.iter().position(|&i| i == 0).unwrap() >= RECENT_RECORDS);
            reranked
        },
        protect,
    )
}

#[test]
fn memory_vector_head_recovers_one_buried_record_without_displacing_a_ranked_hit() {
    let rows = history(HEAD);
    let baseline = recall(&rows, 16, false, false);
    assert!(!baseline.contains(&HEAD.to_owned()));
    assert!(baseline.ends_with(&rows[41..]));
    let protected = recall(&rows, 16, false, true);
    assert_eq!(protected.first().map(String::as_str), Some(HEAD));
    assert_eq!(
        protected[1..],
        baseline[..16]
            .iter()
            .chain(&baseline[17..])
            .cloned()
            .collect::<Vec<_>>()
    );
    assert_eq!(protected.len(), MAX_RECORDS);
}

#[test]
fn memory_vector_head_respects_shallow_lanes_paid_order_and_byte_limit() {
    let rows = history(HEAD);
    for (width, reranked) in [(8, false), (16, true)] {
        assert_eq!(
            recall(&rows, width, reranked, true),
            recall(&rows, width, reranked, false)
        );
    }

    let long = HEAD.repeat(MAX_BYTES / HEAD.len());
    let rows = history(&long);
    let baseline = recall(&rows, 16, false, false);
    assert!(!baseline.contains(&long));
    assert_eq!(recall(&rows, 16, false, true), baseline);
}

#[test]
fn memory_vector_head_keeps_recent_evidence_with_query_support() {
    let mut rows = history(HEAD);
    for row in &mut rows[41..] {
        row.push_str(" gangway");
    }
    let baseline = recall(&rows, 16, false, false);
    assert!(!baseline.contains(&HEAD.to_owned()));
    assert_eq!(recall(&rows, 16, false, true), baseline);
}
