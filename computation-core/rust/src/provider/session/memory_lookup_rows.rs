//! Per-request reuse of strictly validated observations differing only in rev.
use super::{Evidence, NameQuery};
use crate::fx::{FxHashMap, FxHashSet};
use crate::provider::memory_observation::{
    observation_with_revision, BorrowedObservation, MAX_ROW_BYTES,
};
use std::collections::hash_map::Entry;

pub(super) enum Parsed<'a> {
    Original(Option<BorrowedObservation<'a>>),
    Repeat { rev: u64, source: usize },
}

impl Parsed<'_> {
    pub(super) fn revision(&self) -> Option<u64> {
        Some(match self {
            Self::Original(row) => row.as_ref()?.rev,
            Self::Repeat { rev, .. } => *rev,
        })
    }
}

// Only reuse the exact tail of a previously parsed envelope. Check the
// replacement integer against JSON syntax, u64 range and the whole-row limit.
// Other layouts (including escaped keys) go through the normal decoder.
fn revision_body(text: &str) -> Option<(u64, &str)> {
    if text.len() > MAX_ROW_BYTES {
        return None;
    }
    let (digits, body) = text.strip_prefix(r#"{"rev":"#)?.split_once(',')?;
    if !matches!(digits.as_bytes().first(), Some(b'1'..=b'9')) {
        return None;
    }
    Some((digits.parse().ok()?, body))
}

// A strictly increasing prefix proves byte inequality only. It does not
// validate the JSON, establish event order or make a row an observation.
fn distinct_prefixes(records: &[String]) -> bool {
    let mut previous = 0;
    records.iter().all(|record| {
        let Some((rev, _)) = revision_body(record) else {
            return false;
        };
        let increasing = rev > previous;
        previous = rev;
        increasing
    })
}

pub(super) fn newest_unique(mut records: Vec<String>) -> Vec<String> {
    use crate::provider::store::MEMORY_HISTORY_LIMIT;
    let excess = records.len().saturating_sub(MEMORY_HISTORY_LIMIT);
    if excess != 0 {
        records.drain(..excess);
    }
    if distinct_prefixes(&records) {
        return records;
    }
    let mut keep = [false; MEMORY_HISTORY_LIMIT];
    let mut seen = FxHashSet::with_capacity_and_hasher(records.len(), Default::default());
    for (i, text) in records.iter().enumerate().rev() {
        keep[i] = seen.insert(text.as_str());
    }
    if seen.len() != records.len() {
        let mut mask = keep.into_iter();
        records.retain(|_| mask.next().expect("one decision per record"));
    }
    records
}

pub(super) fn parse(records: &[String]) -> impl Iterator<Item = Parsed<'_>> {
    let mut known = FxHashMap::with_capacity_and_hasher(records.len().min(32), Default::default());
    records.iter().enumerate().map(move |(i, text)| {
        let Some((rev, body)) = revision_body(text) else {
            return Parsed::Original(observation_with_revision(text));
        };
        // Hash a previously unseen body only once. Invalid rows never become
        // sources, even when another row has exactly the same suffix.
        let slot = match known.entry(body) {
            Entry::Occupied(slot) => {
                return Parsed::Repeat {
                    rev,
                    source: *slot.get(),
                }
            }
            Entry::Vacant(slot) => slot,
        };
        let row = observation_with_revision(text);
        if row.is_some() {
            slot.insert(i);
        }
        Parsed::Original(row)
    })
}

// All selection, rank capture and fill indices still refer to the original
// rows. Only the immutable graph and name matches are shared within a query.
pub(super) struct EvidenceRows {
    entries: Vec<Option<Evidence>>,
    // Empty for one-to-one lookups. Otherwise map every record (including
    // malformed rows) to its original entry without writing an Evidence
    // placeholder for every repeated revision.
    slots: Vec<usize>,
}

impl EvidenceRows {
    pub(super) fn owned(entries: Vec<Option<Evidence>>) -> Self {
        Self {
            entries,
            slots: Vec::new(),
        }
    }

    pub(super) fn build(records: &[String], query: &NameQuery) -> Self {
        Self::from_parsed(records, query, parse(records))
    }

    pub(super) fn from_parsed<'a>(
        records: &[String],
        query: &NameQuery,
        parsed: impl Iterator<Item = Parsed<'a>>,
    ) -> Self {
        // The upper bound is known. Growing a vector of large Evidence values
        // repeatedly penalizes mixed histories with few reusable sightings.
        let mut rows = Self::owned(Vec::with_capacity(records.len()));
        for (i, row) in parsed.enumerate() {
            match row {
                Parsed::Original(row) => {
                    if !rows.slots.is_empty() {
                        rows.slots.push(rows.entries.len());
                    }
                    rows.entries.push(row.map(|obs| {
                        Evidence::from_observation(&records[i], obs.timeline, obs.seen, query)
                    }));
                }
                Parsed::Repeat { source, .. } => {
                    if rows.slots.is_empty() {
                        rows.slots.reserve(records.len());
                        rows.slots.extend(0..i);
                    }
                    rows.slots.push(rows.slots[source]);
                }
            }
        }
        rows
    }

    pub(super) fn view(&self) -> Vec<Option<&Evidence>> {
        if self.slots.is_empty() {
            return self.entries.iter().map(Option::as_ref).collect();
        }
        self.slots
            .iter()
            .map(|&slot| self.entries[slot].as_ref())
            .collect()
    }

    pub(super) fn ranking_representatives(&self) -> Vec<usize> {
        // Visit the newest revision of each shared entry first. Independent
        // spellings still require equality of the decoded timeline and seen.
        let mut keys = FxHashSet::with_capacity_and_hasher(self.entries.len(), Default::default());
        let mut newest = Vec::with_capacity(self.entries.len());
        let mut visit = |i: usize, slot: usize| {
            if self.entries[slot]
                .as_ref()
                .is_none_or(|entry| keys.insert(entry.ranking_key()))
            {
                newest.push(i);
            }
        };
        if self.slots.is_empty() {
            for i in (0..self.entries.len()).rev() {
                visit(i, i);
            }
        } else {
            let mut visited = vec![false; self.entries.len()];
            for (i, &slot) in self.slots.iter().enumerate().rev() {
                if !visited[slot] {
                    visited[slot] = true;
                    visit(i, slot);
                }
            }
        }
        newest.reverse();
        newest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_lookup_unique_window_keeps_last_exact_copy_not_last_revision() {
        use crate::provider::store::MEMORY_HISTORY_LIMIT;
        let mut rows: Vec<_> = (1..=MEMORY_HISTORY_LIMIT + 3)
            .map(|rev| format!(r#"{{"rev":{rev},"seen":{{"v":1}}}}"#))
            .collect();
        assert!(distinct_prefixes(&rows));
        assert_eq!(newest_unique(rows.clone()), rows[3..]);
        rows[11] = rows[9].replace(":1}", ":2}");
        rows[33] = rows[9].clone();
        rows[44] = "not JSON".into();
        rows[51] = rows[44].clone();
        assert!(!distinct_prefixes(&rows));
        let expected: Vec<_> = rows[3..]
            .iter()
            .enumerate()
            .filter(|(i, row)| !rows[i + 4..].contains(row))
            .map(|(_, row)| row.clone())
            .collect();
        assert_eq!(newest_unique(rows), expected);
    }

    #[test]
    fn memory_lookup_evidence_shares_only_validated_rows_within_one_query() {
        let first = r#"{"rev":1,"seen":{"hall":{"id":1,"name":"amber"}},"timeline":"lab"}"#;
        let rows = vec![
            first.to_owned(),
            first.replace(":1,\"seen", ":2,\"seen"),
            first.replace(":1,\"seen", ":02,\"seen"),
            first.replace("lab", "next"),
            first.replace("amber", "blue"),
            "note".into(),
        ];
        let graph = EvidenceRows::build(&rows, &NameQuery::new("amber"));
        let view = graph.view();
        assert!(std::ptr::eq(view[0].unwrap(), view[1].unwrap()));
        assert!(view[2].is_none() && view[5].is_none());
        for i in [3, 4] {
            assert!(!view[i].unwrap().same_sighting(view[1].unwrap()));
        }
        assert_eq!(
            super::super::memory_graph::ranking_representatives(&view),
            [1, 2, 3, 4, 5]
        );
        assert_eq!(view[1].unwrap().names().1.len(), 1);
        assert_eq!(graph.ranking_representatives(), [1, 2, 3, 4, 5]);
        let other = EvidenceRows::build(&rows, &NameQuery::new("blue"));
        assert!(other.view()[1].unwrap().names().1.is_empty());
    }

    #[test]
    fn memory_lookup_compact_slots_keep_newest_original_indices() {
        let mut rows = Vec::new();
        for i in 1..=192 {
            rows.push(match i % 7 {
                0 => "not an observation".to_owned(),
                1 => format!(r#"{{"rev":{i},"seen":{{"x":1}},"timeline":"lab"}}"#),
                2 => format!(r#"{{"rev":{i},"seen":{{"x":1}},"timeline":"other"}}"#),
                3 => format!(r#"{{"rev":{i},"seen":{{"x":2}},"timeline":"lab"}}"#),
                _ => format!(r#"{{"rev":{i}, "seen":{{"x":1}},"timeline":"lab"}}"#),
            });
            let compact = EvidenceRows::build(&rows, &NameQuery::new(""));
            let decoded: Vec<_> = rows.iter().map(|r| Evidence::parse(r)).collect();
            let reference: Vec<_> = decoded.iter().map(Option::as_ref).collect();
            assert_eq!(
                compact.ranking_representatives(),
                super::super::memory_graph::ranking_representatives(&reference)
            );
            let view = compact.view();
            assert_eq!(view.len(), rows.len());
            for (a, b) in view.iter().zip(&reference) {
                assert_eq!(a.map(Evidence::ranking_key), b.map(Evidence::ranking_key));
            }
        }
    }

    #[test]
    fn memory_lookup_reuse_agrees_with_decoder_at_revision_and_size_boundaries() {
        let row =
            |digits: &str| format!(r#"{{"rev":{digits},"seen":{{"a":"x"}},"timeline":"lab"}}"#);
        let mut records: Vec<_> = [
            "1",
            "2",
            "18446744073709551615",
            "18446744073709551616",
            "0",
            "-1",
            "+2",
            "02",
            "2.0",
            "1e1",
            " 2",
            "2 ",
            "",
        ]
        .into_iter()
        .map(row)
        .collect();
        records.extend([
            row("3").replace("lab", "alt"),
            row("4").replace("\"x\"", "\"y\""),
            row("5").replace("\"seen\"", "\"rev\":6,\"seen\""),
            row("6").replace("\"seen\"", "\"rev\":6,\"seen\""),
        ]);
        let full = row("7").replace(
            "\"x\"",
            &format!("\"x{}\"", "a".repeat(MAX_ROW_BYTES - row("7").len())),
        );
        records.push(full.clone());
        records.push(full.replace(":7,", ":88,"));
        let parsed: Vec<_> = parse(&records).collect();
        assert!(matches!(parsed[1], Parsed::Repeat { rev: 2, source: 0 }));
        for (text, cached) in records.iter().zip(&parsed) {
            let expected = observation_with_revision(text);
            let actual = match cached {
                Parsed::Original(row) => row.as_ref().map(|v| (v.rev, &v.timeline, &v.seen)),
                Parsed::Repeat { rev, source } => {
                    let Parsed::Original(Some(v)) = &parsed[*source] else {
                        panic!("invalid reuse source")
                    };
                    Some((*rev, &v.timeline, &v.seen))
                }
            };
            assert_eq!(
                actual,
                expected.as_ref().map(|v| (v.rev, &v.timeline, &v.seen))
            );
        }
    }
}
