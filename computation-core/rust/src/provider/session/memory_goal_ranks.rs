use super::memory_graph::Evidence;
use crate::provider::memory_remote::VectorMatches;
use std::collections::HashMap;

#[derive(Eq, Hash, PartialEq)]
pub(super) enum Key {
    Exact(String),
    Sighting(String, String),
}

fn key(record: &str) -> Key {
    match Evidence::parse(record) {
        Some(entry) => {
            let (timeline, sighting) = entry.ranking_key();
            Key::Sighting(timeline.to_owned(), sighting.to_owned())
        }
        None => Key::Exact(record.to_owned()),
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

pub(super) fn capture(records: &[String], indices: &[usize]) -> Vec<Key> {
    indices.iter().map(|&i| key(&records[i])).collect()
}

pub(super) fn capture_cluster(records: &[String], indices: [usize; 3]) -> [Key; 3] {
    indices.map(|i| key(&records[i]))
}

pub(super) fn capture_head(records: &[String], index: usize) -> Key {
    key(&records[index])
}

impl GoalRanks {
    pub(super) fn replay_vector(&self, records: &[String]) -> VectorMatches {
        if self.vector.is_empty() && self.clauses.is_empty() && self.scouted_head.is_none() {
            return VectorMatches::default();
        }
        let current: HashMap<_, _> = records
            .iter()
            .enumerate()
            .map(|(i, r)| (key(r), i))
            .collect();
        let replay = |keys: &[Key]| {
            keys.iter()
                .filter_map(|k| current.get(k).copied())
                .collect()
        };
        VectorMatches {
            primary: replay(&self.vector),
            clauses: replay(&self.clauses),
            scouted_head: self
                .scouted_head
                .as_ref()
                .and_then(|k| current.get(k).copied()),
            clause_cluster: self
                .clause_cluster
                .as_ref()
                .and_then(|[first, second, third]| {
                    Some([
                        *current.get(first)?,
                        *current.get(second)?,
                        *current.get(third)?,
                    ])
                }),
        }
    }

    pub(super) fn replay_rerank(&self, records: &[String], ranking: &mut [usize]) {
        if self.reranked.is_empty() {
            return;
        }
        let previous: HashMap<_, _> = self
            .reranked
            .iter()
            .enumerate()
            .map(|(i, k)| (k, i))
            .collect();
        let mut matched: Vec<_> = ranking
            .iter()
            .enumerate()
            .filter_map(|(slot, &i)| previous.get(&key(&records[i])).map(|&r| (slot, r, i)))
            .collect();
        // Only reorder documents the remote actually compared. Keep the
        // slots held by new matches or never-reranked documents unchanged.
        let slots: Vec<_> = matched.iter().map(|&(slot, _, _)| slot).collect();
        matched.sort_unstable_by_key(|&(_, r, _)| r);
        for (slot, (_, _, i)) in slots.into_iter().zip(matched) {
            ranking[slot] = i;
        }
    }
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
    let recorded = GoalRanks {
        vector: capture(&initial, &[2, 0]),
        clauses: capture(&initial, &[2, 1]),
        clause_cluster: Some(capture_cluster(&initial, [2, 1, 0])),
        scouted_head: Some(capture_head(&initial, 2)),
        reranked: capture(&initial, &[2, 0, 1]),
    };
    let authorized = vec![
        observation(4, "hall", "open"),
        observation(5, "hall", "locked"),
        observation(6, "hall", "jammed"),
        observation(7, "garden", "owner left"),
    ];
    let vectors = recorded.replay_vector(&authorized);
    assert_eq!(vectors.primary, [1]);
    assert_eq!(vectors.clauses, [0]);
    assert!(vectors.clause_cluster.is_none());
    assert!(vectors.scouted_head.is_none());
    let mut ranked = [0, 2, 1, 3];
    recorded.replay_rerank(&authorized, &mut ranked);
    assert_eq!(ranked, [1, 2, 0, 3]);
}
