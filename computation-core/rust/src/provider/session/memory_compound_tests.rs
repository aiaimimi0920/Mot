use super::*;
use serde_json::json;

#[test]
fn memory_compound_prompt_keeps_both_clues_when_one_topic_dominates() {
    let pairs = [
        (
            "northern brass gate hinges barricade stairwell hinges locking bolt",
            "opal whistle",
            "; ",
        ),
        (
            "western stone bridge arch masonry grout rampart footpath parapet",
            "jade compass",
            "？",
        ),
        (
            "eastern wooden drawbridge rope chain iron crank platform sluice",
            "amber socket",
            "?\n",
        ),
        (
            "southern steel walkway railing plank guardrail tower rivet supports",
            "ruby beacon",
            "\n",
        ),
    ];
    let mut fused_hits = [0; 2];
    let mut hits = [0; 2];
    for (topic, clue, separator) in pairs {
        let query = format!("{topic} blueprint verified{separator}{clue}");
        let clue_terms: Vec<_> = clue.split_whitespace().collect();
        let [one, other] = clue_terms.as_slice() else {
            unreachable!()
        };
        let observation = |rev, id, note: &str| {
            json!({"rev":rev,"timeline":"fort","seen":{"objects":[{"object_id":id,"note":note}]}})
                .to_string()
        };
        let left = observation(1, 1, &format!("{topic} blueprint verified"));
        let right = observation(2, 2, clue);
        let mut records = vec![left.clone(), right.clone()];
        for i in 3..39 {
            records.push(observation(i, i, &format!("{topic} {one}")));
        }
        for i in 39..70 {
            records.push(observation(i, i, other));
        }
        for i in 70..80 {
            records.push(observation(i, i, "unrelated weather"));
        }
        // Same term lanes and RRF weights, without the early coverage slots.
        // These short rows have unique entity IDs and no graph neighbors.
        let routes = memory_rank::query_routes(&query, "");
        let (ranks, _) = memory_rank::lexical(&records, &routes.terms, routes.clause_count);
        let fused = memory_rank::fuse(
            records.len(),
            ranks
                .into_iter()
                .enumerate()
                .map(|(lane, rank)| (rank, if lane == 0 { 1.0 } else { 0.45 })),
        );
        let mut chosen = HashSet::new();
        let fused_only: Vec<_> = (0..records.len())
            .rev()
            .take(RECENT_RECORDS)
            .chain(fused)
            .filter(|&i| chosen.insert(i))
            .take(MAX_RECORDS)
            .map(|i| records[i].as_str())
            .collect();
        assert!(fused_only.iter().map(|text| text.len()).sum::<usize>() <= MAX_BYTES);
        for (i, label) in [&left, &right].into_iter().enumerate() {
            fused_hits[i] += usize::from(fused_only.contains(&label.as_str()));
        }
        let output = select(records, Some(&query));
        // Partial matches on either side are not the marked observations.
        hits[0] += usize::from(output.contains(&left));
        hits[1] += usize::from(output.contains(&right));
        assert!(output.len() <= MAX_RECORDS);
        assert!(output.iter().map(String::len).sum::<usize>() <= MAX_BYTES);
    }
    eprintln!(
        "COMPOUND_COVERAGE fused_major={}/4 fused_minor={}/4 major={}/4 minor={}/4",
        fused_hits[0], fused_hits[1], hits[0], hits[1]
    );
    assert_eq!(
        fused_hits,
        [4, 0],
        "the pressure control must miss the minor clause"
    );
    assert_eq!(
        hits,
        [4, 4],
        "a dominant clause must not erase a separate clue"
    );
}

#[test]
fn memory_compound_anchor_needs_two_separate_substantial_matches() {
    let rows = ["amber key and ruby beacon", "amber", "beacon"].map(str::to_owned);
    let routes = memory_rank::query_routes("amber key; ruby beacon", "");
    let (lanes, anchors) = memory_rank::lexical(&rows, &routes.terms, routes.clause_count);
    assert_eq!(lanes.len(), 3);
    assert!(anchors.is_empty(), "same best record needs no extra slot");

    let rows = ["amber key", "beacon", "ruby"].map(str::to_owned);
    let (_, anchors) = memory_rank::lexical(&rows, &routes.terms, routes.clause_count);
    assert!(
        anchors.is_empty(),
        "two partial hits cannot claim the second slot"
    );
}
