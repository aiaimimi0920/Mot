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

#[test]
fn memory_goal_replay_requires_a_surviving_comparison_to_suppress_vector_recovery() {
    let rows = history(HEAD);
    let without_order = recall(&rows, 16, false, true);
    let with_order = recall(&rows, 16, true, true);
    assert_eq!(without_order[0], HEAD);
    assert!(!with_order.iter().any(|text| text == HEAD));

    // The original rerank compared archive records. The next round has a
    // different pool, but still has the independently ranked vector lane.
    let mut initial = rows[..16].to_vec();
    initial.extend((0..32).map(|i| format!("revoked archive entry {i}")));
    for surviving in [0, 1, 2] {
        let paid: Vec<_> = (1..=surviving).chain(16..48 - surviving).collect();
        let captured = GoalRanks {
            vector: goal_ranks::capture(&initial, &(0..16).collect::<Vec<_>>()),
            reranked: goal_ranks::capture(&initial, &paid),
            ..Default::default()
        };
        let replay = select_ranked(rows.clone(), QUERY, "", Ranking::Continue(&captured));
        assert!(replay.iter().all(|text| !text.contains("revoked archive")));
        assert_eq!(
            replay,
            if surviving < 2 {
                &without_order
            } else {
                &with_order
            }
            .as_slice(),
            "surviving={surviving}"
        );
    }
}
