//! A small speculative batch is considered separately from the established ranks.
use super::*;
use crate::provider::memory_remote::{clause_head, frontier_probe};

const PREFIX: usize = 72;
const VARIANTS: [&str; 4] = ["prefix", "expanded", "head", "decisive_head"];
pub(super) type Totals = [[usize; 6]; VARIANTS.len()];

pub(super) fn compare(
    totals: &mut Totals,
    suite: &str,
    order: &str,
    records: &[String],
    cases: &[Case<'_>],
    base: &[&str],
    vectors: &[Vec<f64>],
    docs: &HashMap<&str, &Vec<f64>>,
) {
    let prefix: HashSet<_> = base[..PREFIX].iter().copied().collect();
    let probe = frontier_probe(&base[..96]);
    let prefix_embedding = |text: &str| prefix.contains(text).then(|| docs[text].as_slice());
    let rows: HashSet<_> = prefix
        .iter()
        .copied()
        .chain(probe.iter().copied())
        .collect();
    let embedding = |text: &str| rows.contains(text).then(|| docs[text].as_slice());
    let stats = totals;
    for ((key, query, expected), vectors) in cases.iter().zip(vectors.chunks_exact(3)) {
        let main = &vectors[0];
        let mut prefix_rank = rank_unique(main, records, prefix_embedding).unwrap();
        let mut expanded_rank = rank_unique(main, records, embedding).unwrap();
        let candidate = expanded_rank
            .first()
            .copied()
            .filter(|&i| !prefix.contains(records[i].as_str()));
        let checked = candidate.filter(|&i| clause_head(main, records, embedding) == Some(i));
        prefix_rank.truncate(partial_top_k(PREFIX));
        expanded_rank.truncate(partial_top_k(rows.len()));
        let (clauses, cluster) = if query_pair(query).is_some() {
            clause_matches(&vectors[1..3], records, prefix_embedding)
        } else {
            (Vec::new(), None)
        };
        let mut before = Vec::new();
        for (arm, variant) in VARIANTS.into_iter().enumerate() {
            let (primary, clauses, clause_cluster) = match arm {
                1 if query_pair(query).is_some() => {
                    let (heads, cluster) = clause_matches(&vectors[1..3], records, embedding);
                    (expanded_rank.clone(), heads, cluster)
                }
                1 => (expanded_rank.clone(), Vec::new(), None),
                _ => (prefix_rank.clone(), clauses.clone(), cluster),
            };
            let head = match arm {
                2 => candidate,
                3 => checked,
                _ => None,
            };
            let scouted_head = head.filter(|_| query_pair(query).is_none());
            let selected = super::super::super::super::select_with_rankers_policy(
                records.to_vec(),
                query,
                "",
                |_| VectorMatches {
                    primary,
                    clauses,
                    clause_cluster,
                    scouted_head,
                },
                |_, _| false,
                true,
            );
            let stat = &mut stats[arm];
            stat[0] += Score::default().add(&selected, expected, records);
            stat[1] += expected.len();
            if arm == 0 {
                before = selected;
                continue;
            }
            let had = |text: &&str| before.iter().any(|r| r == *text);
            let has = |text: &&str| selected.iter().any(|r| r == *text);
            stat[2] += expected
                .iter()
                .filter(|text| had(text) && !has(text))
                .count();
            stat[3] += selected
                .iter()
                .filter(|text| !before.contains(text) && !expected.contains(&text.as_str()))
                .count();
            stat[4] += usize::from(expected.is_empty() && selected != before);
            stat[5] += usize::from(head.is_some());
            for text in expected {
                if had(text) != has(text) {
                    eprintln!("FRONTIER_PROBE_CHANGE {suite}/{order}/{key} extra={} arm={variant} gain={} {text:?}", probe.len(), has(text));
                }
            }
        }
    }
}

pub(super) fn report(suite: &str, totals: Totals) {
    for (arm, [hits, possible, lost, other, unknown, offered]) in VARIANTS.into_iter().zip(totals) {
        eprintln!("FRONTIER_PROBE {suite} work={PREFIX}+up_to_4 arm={arm} hits={hits}/{possible} losses={lost} other={other} unknown_changes={unknown} head_candidates={offered}");
    }
    assert_eq!(&totals[3][2..5], &[0, 0, 0], "{suite}");
    if suite == "archive" {
        assert!(totals[3][0] > totals[0][0], "{suite}");
    }
}
