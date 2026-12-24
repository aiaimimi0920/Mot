//! Resolve value lookups only inside one authorized, unambiguous collection.
use super::{
    lookup_rows::{self, EvidenceRows, Parsed},
    Evidence, NameQuery,
};
use crate::fx::FxHashMap;
use crate::provider::memory_observation::{seen_entity_identity, seen_get, SeenVal};

use crate::provider::memory_lookup_request as request;
use request::{numbered, Lookup, Noun, Target};

#[path = "memory_number_focus.rs"]
mod number_focus;
#[path = "memory_series.rs"]
mod series;
pub(in crate::provider::session) use number_focus::{
    focused_endpoints, focused_followup, focused_number,
};
pub(in crate::provider) use series::observed_series;

#[derive(Clone, Copy)]
struct Member<'a> {
    id: u64,
    numbered_name: Option<&'a str>,
    position: Option<&'a str>,
    entity: &'a [(std::borrow::Cow<'a, str>, SeenVal<'a>)],
    seen: &'a SeenVal<'a>,
}

#[derive(Clone, Copy, PartialEq)]
struct Collection<'a> {
    timeline: &'a str,
    part: &'a str,
    list: &'a str,
    key: &'a str,
}

fn members<'a>(observations: &'a [Parsed<'_>]) -> Option<(Collection<'a>, Vec<Member<'a>>)> {
    let mut collection = None;
    let mut previous_rev = 0;
    let mut rows = Vec::with_capacity(observations.len());
    for record in observations {
        let rev = record.revision()?;
        // The same timeline may reappear after a reset. Do not join histories
        // across a revision rollback or an ambiguous same-revision event.
        if rev <= previous_rev {
            return None;
        }
        previous_rev = rev;
        let row = match record {
            Parsed::Repeat { source, .. } => {
                rows.push(rows[*source]);
                continue;
            }
            Parsed::Original(row) => row.as_ref()?,
        };
        let (Some(timeline), SeenVal::Obj(parts)) = (&row.timeline, &row.seen) else {
            return None;
        };
        let [(part, SeenVal::Obj(fields))] = &parts[..] else {
            return None;
        };
        let (list, SeenVal::Arr(items)) =
            fields.iter().find(|(_, v)| matches!(v, SeenVal::Arr(_)))?
        else {
            return None;
        };
        let [SeenVal::Obj(entity)] = &items[..] else {
            return None;
        };
        let mut ids = entity.iter().filter(|(k, v)| seen_entity_identity(k, v));
        let (key, value) = ids.next()?;
        let id = value.as_u64()?;
        if id == 0
            || !key.ends_with("_number")
            || ids.next().is_some()
            || entity
                .iter()
                .any(|(_, v)| matches!(v, SeenVal::Obj(_) | SeenVal::Arr(_)))
        {
            return None;
        }
        // A redundant event pointer (e.g. selected_sensor_number) may
        // accompany the list, but never discard another subject or event.
        if !fields.iter().all(|(k, v)| {
            k == list
                || (k
                    .strip_suffix(key.as_ref())
                    .is_some_and(|p| p.ends_with('_'))
                    && v.as_u64() == Some(id))
        }) {
            return None;
        }
        let identity = Collection {
            timeline,
            part,
            list,
            key,
        };
        if *collection.get_or_insert(identity) != identity {
            return None;
        }
        let numbered_name = match seen_get(entity, "label")
            .and_then(SeenVal::as_str)
            .and_then(numbered)
        {
            Some((number, _)) if number != id => return None,
            Some((_, name)) => Some(name),
            None => None,
        };
        rows.push(Member {
            id,
            numbered_name,
            position: seen_get(entity, "position").and_then(SeenVal::as_str),
            entity,
            seen: &row.seen,
        });
    }
    Some((collection?, rows))
}

fn consistent_labels(rows: &[Member<'_>], noun: &str) -> bool {
    rows.iter().all(|row| {
        row.numbered_name
            .is_some_and(|name| noun.is_empty() || name == noun)
    })
}

fn resolve(target: Target<'_>, rows: &[Member<'_>], kind: &str) -> Option<u64> {
    match target {
        Target::Number(id, noun) => {
            (consistent_labels(rows, noun) && rows.iter().any(|row| row.id == id)).then_some(id)
        }
        Target::Position(pos, noun) => {
            match noun {
                Some(Noun::IdentityField(name)) if name != kind => return None,
                Some(Noun::DisplayLabel(name)) if !consistent_labels(rows, name) => return None,
                _ => {}
            }
            // The location must name one object, and that object must not move.
            let id = rows.iter().find(|row| row.position == Some(pos))?.id;
            rows.iter()
                .all(|row| {
                    matches!(row.position, Some("left" | "center" | "right"))
                        && (row.id == id) == (row.position == Some(pos))
                })
                .then_some(id)
        }
    }
}

struct Scope {
    keep: Vec<bool>,
    // Indices after filtering, never indices into the original candidate pool.
    pair_latest: Option<[usize; 2]>,
}

fn scope(lookup: Lookup<'_>, observations: &[Parsed<'_>]) -> Option<Scope> {
    let (collection, rows) = members(observations)?;
    let kind = collection.key.strip_suffix("_number")?;
    scope_for(lookup, &rows, kind)
}

fn scope_for(lookup: Lookup<'_>, rows: &[Member<'_>], kind: &str) -> Option<Scope> {
    let resolve = |target| resolve(target, rows, kind);
    let mut pair = None;
    let (mut keep, compact): (Vec<bool>, _) = match lookup {
        Lookup::One { target, compact } => {
            let id = resolve(target)?;
            (rows.iter().map(|row| row.id == id).collect(), compact)
        }
        Lookup::Pair(left, right) => {
            let (a, b) = (resolve(left)?, resolve(right)?);
            if a == b {
                return None;
            }
            pair = Some([a, b]);
            (
                rows.iter().map(|row| row.id == a || row.id == b).collect(),
                true,
            )
        }
        Lookup::All(noun) => {
            if !consistent_labels(rows, noun) {
                return None;
            }
            (vec![true; rows.len()], true)
        }
    };
    if compact {
        // Per object, keep the original first and last rows of each unchanged
        // run. Another member can interleave; A -> B -> A is three runs.
        let mut runs = FxHashMap::<u64, (usize, usize)>::default();
        for (i, row) in rows.iter().enumerate() {
            if !keep[i] {
                continue;
            }
            let (first, last) = runs.entry(row.id).or_insert((i, i));
            if rows[*last].seen != row.seen {
                *first = i;
            } else if *first != *last {
                keep[*last] = false;
            }
            *last = i;
        }
    }
    let pair_latest = pair.map(|ids| {
        let mut latest = [0; 2];
        for (i, row) in rows
            .iter()
            .zip(&keep)
            .filter_map(|(row, keep)| keep.then_some(row))
            .enumerate()
        {
            latest[usize::from(row.id == ids[1])] = i;
        }
        latest
    });
    Some(Scope { keep, pair_latest })
}

pub(super) fn parse_evidence(
    records: &mut Vec<String>,
    query: &str,
    names: &NameQuery,
) -> (EvidenceRows, Option<[usize; 2]>) {
    let Some(target) = request::parse(query) else {
        return (EvidenceRows::build(records, names), None);
    };
    let observations: Vec<_> = lookup_rows::parse(records).collect();
    let Some(scope) = scope(target, &observations) else {
        // No filtering: all repeat sources still have their original indices.
        return (
            EvidenceRows::from_parsed(records, names, observations.into_iter()),
            None,
        );
    };
    let evidence = observations
        .into_iter()
        .enumerate()
        .filter(|(i, _)| scope.keep[*i])
        .map(|(i, row)| match row {
            // Reparse only retained repeats, without cloning any borrowed tree.
            Parsed::Repeat { .. } => Evidence::parse_for(&records[i], names),
            Parsed::Original(row) => row
                .map(|obs| Evidence::from_observation(&records[i], obs.timeline, obs.seen, names)),
        })
        .collect();
    let evidence = EvidenceRows::owned(evidence);
    let mut mask = scope.keep.into_iter();
    records.retain(|_| mask.next().expect("one decision per record"));
    (evidence, scope.pair_latest)
}

#[cfg(test)]
#[path = "memory_lookup_revision_tests.rs"]
mod revisions;

#[cfg(test)]
#[path = "memory_number_focus_tests.rs"]
mod number_tests;

#[cfg(test)]
mod tests {
    use super::super::{select, MAX_RECORDS};
    use serde_json::json;

    fn row(rev: usize, id: usize, position: &str, value: usize) -> String {
        json!({"rev":rev, "timeline":"main", "seen":{"lab":{"gauges":[{
            "gauge_number":id, "label":format!("{id}号仪表"), "position":position, "reading":value
        }]}}})
        .to_string()
    }

    #[test]
    fn memory_single_lookup_preserves_history_for_the_requested_number_or_position() {
        let first = row(1, 2, "left", 17);
        let updated = row(2, 2, "left", 20);
        let mut pool = vec![first.clone(), updated.clone()];
        pool.extend((3..=48).map(|rev| {
            if rev % 2 == 0 {
                row(rev, 7, "center", 34)
            } else {
                row(rev, 1, "right", 88)
            }
        }));
        for query in [
            "二号仪表的读数是多少？",
            "第２号的读数是多少？",
            "左边的读数是多少？",
        ] {
            let result = select(pool.clone(), Some(query));
            assert_eq!(result, [first.clone(), updated.clone()], "{query}");
        }
        assert_eq!(select(pool, Some("中间的是多少？")).len(), 23);
    }

    #[test]
    fn memory_single_lookup_preserves_context_for_unresolved_or_compound_requests() {
        let rows = vec![
            row(1, 2, "left", 17),
            row(2, 7, "center", 34),
            row(3, 1, "right", 88),
        ];
        for query in [
            "哪个最高？",
            "左边和中间的读数是多少？",
            "二号与七号差多少？",
            "第12号的读数是多少？",
            "左边比右边高多少？",
            "把二号调高到多少？",
            "二号右边的读数是多少？",
            "不是二号，之前是多少？",
            "二号的读数是多少？一号呢？",
            "二号的读数是多少",
            "０２号的读数是多少？",
            "18446744073709551618号的读数是多少？",
        ] {
            assert_eq!(select(rows.clone(), Some(query)), rows, "{query}");
        }
        for other in [
            row(4, 1, "left", 72),
            row(4, 2, "right", 45),
            row(4, 2, "left", 9).replace("main", "old"),
            row(4, 2, "left", 10).replace("gauges", "valves"),
            row(4, 2, "left", 10).replace("gauge_number", "valve_number"),
            row(4, 2, "left", 10).replace("\"gauges\":", "\"selected_gauge_number\":7,\"gauges\":"),
            row(4, 2, "left", 10).replace("\"gauges\":", "\"others\":[],\"gauges\":"),
            json!({"rev":4,"seen":{"lab":{"gauges":[{"gauge_number":2},{"gauge_number":1}]}}})
                .to_string(),
            "unstructured observation".into(),
        ] {
            let mut mixed = rows.clone();
            mixed.push(other);
            assert_eq!(select(mixed.clone(), Some("左边的读数是多少？")), mixed);
        }
        let uniform = (1..=40).map(|rev| row(rev, 7, "center", 34)).collect();
        assert_eq!(select(uniform, Some("中间的是多少？")).len(), MAX_RECORDS);
    }

    #[test]
    fn memory_number_lookup_requires_unambiguous_displayed_numbers() {
        let item = row(1, 12, "center", 99);
        let other = row(2, 2, "right", 3);
        let rows = vec![item.clone(), other.clone()];
        assert_eq!(
            select(rows, Some("第１２号仪表的读数是多少？")),
            [item.clone()]
        );
        for label in ["2号仪表", "二号仪表", "１２号与二号仪表", "仪表"] {
            let rows = vec![item.replace("12号仪表", label), other.clone()];
            assert_eq!(select(rows.clone(), Some("二号是多少？")), rows);
        }
    }
}
