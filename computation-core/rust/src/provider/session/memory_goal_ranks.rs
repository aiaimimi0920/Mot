use super::memory_graph::Evidence;
use crate::{
    fx::FxHashMap,
    provider::{memory_remote::VectorMatches, store::MEMORY_HISTORY_LIMIT},
};

pub(super) struct Key {
    // Some("") is an untagged observation; None is an exact raw record.
    timeline: Option<String>,
    content: String,
}

fn key<'a>(record: &'a str, evidence: Option<&'a Evidence>) -> (Option<&'a str>, &'a str) {
    match evidence {
        Some(entry) => {
            let (timeline, seen) = entry.ranking_key();
            (Some(timeline), seen)
        }
        None => (None, record),
    }
}

/// Sort hints for one player command. These never add documents to the
/// already-authorized candidate pool or survive the goal that collected them.
#[derive(Default)]
pub(in super::super) struct GoalRanks {
    pub(super) vector: Vec<Key>,
    pub(super) clauses: Vec<Key>,
    pub(super) clause_cluster: Option<[Key; 3]>,
    pub(super) scouted_head: Option<Key>,
    pub(super) reranked: Vec<Key>,
}

pub(super) fn capture_key(record: &str, evidence: Option<&Evidence>) -> Key {
    let (timeline, content) = key(record, evidence);
    Key {
        timeline: timeline.map(str::to_owned),
        content: content.to_owned(),
    }
}

#[cfg(test)]
pub(super) fn capture(records: &[String], indices: &[usize]) -> Vec<Key> {
    indices
        .iter()
        .map(|&i| capture_key(&records[i], Evidence::parse(&records[i]).as_ref()))
        .collect()
}

impl GoalRanks {
    #[cfg(test)]
    pub(super) fn replay_vector(&self, records: &[String]) -> VectorMatches {
        let entries: Vec<_> = records.iter().map(|r| Evidence::parse(r)).collect();
        self.replay(
            records
                .iter()
                .zip(&entries)
                .map(|(text, entry)| (text.as_str(), entry.as_ref())),
        )
        .0
    }

    /// Both lanes share a single borrowed index over this round's authorized
    /// representatives. Only indices, never old text, can reach the selector.
    pub(super) fn replay<'a>(
        &self,
        records: impl Iterator<Item = (&'a str, Option<&'a Evidence>)>,
    ) -> (VectorMatches, Vec<usize>) {
        if self.vector.is_empty()
            && self.clauses.is_empty()
            && self.scouted_head.is_none()
            && self.clause_cluster.is_none()
            && self.reranked.is_empty()
        {
            return Default::default();
        }
        let current: FxHashMap<_, _> = records
            .enumerate()
            .map(|(i, (text, evidence))| (key(text, evidence), i))
            .collect();
        let lookup = |k: &Key| {
            current
                .get(&(k.timeline.as_deref(), k.content.as_str()))
                .copied()
        };
        let replay = |keys: &[Key]| keys.iter().filter_map(lookup).collect();
        let vectors = VectorMatches {
            primary: replay(&self.vector),
            clauses: replay(&self.clauses),
            scouted_head: self.scouted_head.as_ref().and_then(lookup),
            clause_cluster: self
                .clause_cluster
                .as_ref()
                .and_then(|[first, second, third]| {
                    Some([lookup(first)?, lookup(second)?, lookup(third)?])
                }),
        };
        (vectors, replay(&self.reranked))
    }
}

/// Keep new matches in their slots. A single surviving document carries no
/// relative order and must not disable the normal semantic rescue paths.
pub(super) fn apply_order(mut order: Vec<usize>, ranking: &mut [usize]) -> bool {
    if order.len() < 2 || ranking.len() < 2 {
        return false;
    }
    let mut positions = [usize::MAX; MEMORY_HISTORY_LIMIT];
    for (slot, &index) in ranking.iter().enumerate() {
        positions[index] = slot;
    }
    order.retain(|&index| positions[index] != usize::MAX);
    if order.len() < 2 {
        return false;
    }
    let mut slots: Vec<_> = order.iter().map(|&index| positions[index]).collect();
    slots.sort_unstable();
    for (slot, index) in slots.into_iter().zip(order) {
        ranking[slot] = index;
    }
    true
}

#[cfg(test)]
#[test]
fn memory_goal_ranks_move_with_exact_sightings_without_importing_old_facts() {
    let observation = |rev, timeline, detail| {
        serde_json::json!({"rev":rev, "timeline":timeline,
            "seen":{"door":{"door_id":1, "detail":detail}}})
        .to_string()
    };
    let initial = vec![
        observation(1, "hall", "locked"),
        observation(2, "hall", "open"),
        observation(3, "archive", "owner left"),
    ];
    let key_at = |i: usize| capture_key(&initial[i], Evidence::parse(&initial[i]).as_ref());
    let recorded = GoalRanks {
        vector: capture(&initial, &[2, 0]),
        clauses: capture(&initial, &[2, 1]),
        clause_cluster: Some([2, 1, 0].map(key_at)),
        scouted_head: Some(key_at(2)),
        reranked: capture(&initial, &[2, 0, 1]),
    };
    let authorized = vec![
        observation(4, "hall", "open"),
        observation(5, "hall", "locked"),
        observation(6, "hall", "jammed"),
        observation(7, "garden", "owner left"),
    ];
    let entries: Vec<_> = authorized.iter().map(|r| Evidence::parse(r)).collect();
    let (vectors, order) = recorded.replay(
        authorized
            .iter()
            .zip(&entries)
            .map(|(r, e)| (r.as_str(), e.as_ref())),
    );
    assert_eq!(vectors.primary, [1]);
    assert_eq!(vectors.clauses, [0]);
    assert!(vectors.clause_cluster.is_none());
    assert!(vectors.scouted_head.is_none());
    let mut ranked = [0, 2, 1, 3];
    assert!(apply_order(order, &mut ranked));
    assert_eq!(ranked, [1, 2, 0, 3]);
}

#[cfg(test)]
#[test]
fn memory_goal_ranks_distinguish_raw_text_from_untagged_sightings_and_unranked_rows() {
    let raw = r#"{"door":"open"}"#;
    let observation = r#"{"rev":1,"seen":{"door":"open"}}"#;
    let entry = Evidence::parse(observation).unwrap();
    let ranks = GoalRanks {
        reranked: vec![
            capture_key(raw, None),
            capture_key(observation, Some(&entry)),
        ],
        ..Default::default()
    };
    let (_, order) = ranks.replay([(observation, Some(&entry)), (raw, None)].into_iter());
    assert_eq!(order, [1, 0]);
    let mut ranked = [0, 2];
    assert!(!apply_order(order, &mut ranked));
    assert_eq!(ranked, [0, 2]);
}

#[cfg(test)]
#[test]
#[ignore = "manual paired release benchmark"]
fn perf_memory_goal_continue_384() {
    use super::{select_ranked, Ranking, MAX_BYTES, MAX_RECORDS};
    use std::hint::black_box;
    let pool: Vec<_> = (0..384)
        .map(|i| {
            // The last 64 revisions have earlier identical sightings. Goal
            // hints use representative positions, not original row offsets.
            let id = i % 320;
            serde_json::json!({"rev": i + 1, "timeline":"hall", "seen":{"panels":[{
                "panel_id":format!("valve_{id}"), "label":format!("北廊压力阀 {id}"),
                "pressure":id % 37, "note":"inspection record: copper latch, seal and gate"
            }]}})
            .to_string()
        })
        .collect();
    let vector: Vec<_> = (224..320).rev().collect();
    let paid: Vec<_> = (288..320).collect();
    let ranks = GoalRanks {
        vector: capture(&pool[64..], &vector),
        reranked: capture(&pool[64..], &paid),
        ..Default::default()
    };
    let query = "核对北廊压力阀的历史读数与 copper latch 的巡检记录";
    let replay = || {
        select_ranked(
            black_box(pool.clone()),
            black_box(query),
            "",
            Ranking::Continue(&ranks),
        )
    };
    let result = replay();
    assert_eq!(result.len(), MAX_RECORDS);
    assert!(result.iter().map(String::len).sum::<usize>() <= MAX_BYTES);
    let selected: Vec<_> = result
        .iter()
        .map(|text| pool.iter().position(|r| r == text).unwrap())
        .collect();
    println!("GOAL_CONTINUE_SELECTED {selected:?}");
    assert_eq!(selected, (352..368).chain(376..384).collect::<Vec<_>>());
    crate::provider::perf::measure("memory-goal-continue-384", 60, || {
        black_box(replay());
    });
}
