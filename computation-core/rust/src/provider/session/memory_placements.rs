//! Validate stable placement histories. Without a verified public board,
//! only trim intermediate repeats and never suppress a different subject.
use super::lookup_rows::{parse, Parsed};
use crate::fx::FxHashSet;
use crate::provider::memory_observation::{seen_entity_identity, seen_get, SeenVal};
use std::borrow::Cow;

#[path = "memory_placement_focus.rs"]
mod focus;
pub(in crate::provider::session) use focus::focused_placements;

// A whole question, not a substring: counts, ordered events, instructions
// and unresolved aliases must keep the original chronology and multiplicity.
fn subjects(query: &str) -> Option<(&str, Option<&str>)> {
    if let Some(pair) = query
        .strip_prefix("找出")
        .and_then(|s| s.strip_suffix("的两个位置"))
    {
        let (left, right) = pair.split_once(['和', '与'])?;
        return Some((left.strip_prefix('旧').unwrap_or(left), Some(right)));
    }
    let q = query.strip_suffix(['?', '？'])?;
    for suffix in ["在哪", "在哪里", "在什么位置", "是几号"] {
        if let Some(s) = q.strip_suffix(suffix) {
            let s = s.strip_prefix("刚开局").unwrap_or(s);
            let name = ["那张", "那个", "那只"]
                .iter()
                .find_map(|p| s.strip_prefix(p))
                .unwrap_or(s);
            return Some((name, None));
        }
    }
    let s = q
        .strip_prefix("where is ")
        .or_else(|| q.strip_prefix("where was "))
        .or_else(|| q.strip_prefix("what position was ")?.strip_suffix(" at"))?;
    let s = s.strip_prefix("the ").unwrap_or(s);
    Some((s.strip_prefix("other ").unwrap_or(s), None))
}

struct Sighting<'a> {
    index: usize,
    rev: u64,
    tagged: bool,
    part: &'a str,
    list: &'a str,
    kind: &'a str,
    id: u64,
    pos: (u64, u64),
    fields: &'a [(Cow<'a, str>, SeenVal<'a>)],
}

const NAMES: [&str; 4] = ["name", "name_zh", "label", "symbol"];

fn matches_name<'a>(subject: &str, kind: &str, get: impl Fn(&str) -> Option<&'a str>) -> bool {
    let short = subject.strip_suffix(kind).and_then(|s| s.strip_suffix(' '));
    NAMES.into_iter().filter_map(get).any(|name| {
        !name.trim().is_empty()
            && (subject.eq_ignore_ascii_case(name)
                || short.is_some_and(|s| s.eq_ignore_ascii_case(name)))
    })
}

impl Sighting<'_> {
    fn matches(&self, subject: &str) -> bool {
        matches_name(subject, self.kind, |key| {
            seen_get(self.fields, key)?.as_str()
        })
    }
}

// Each original maps to its final occurrence; repeat slots are never sources.
fn inspect(
    records: &[String],
    mut visit: impl FnMut(Sighting<'_>) -> Option<()>,
) -> Option<(u64, Vec<Option<usize>>)> {
    let mut collection = None;
    let mut ids = FxHashSet::default();
    let mut positions = FxHashSet::default();
    let mut previous = 0;
    let mut last = vec![None; records.len()];
    for (i, row) in parse(records).enumerate() {
        let rev = match &row {
            Parsed::Original(obs) => obs.as_ref()?.rev,
            Parsed::Repeat { rev, .. } => *rev,
        };
        if rev <= previous {
            return None;
        }
        previous = rev;
        let obs = match row {
            Parsed::Repeat { source, .. } => {
                last[source] = Some(i);
                continue;
            }
            Parsed::Original(row) => row?,
        };
        let SeenVal::Obj(parts) = &obs.seen else {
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
        let mut keys = entity.iter().filter(|(k, v)| seen_entity_identity(k, v));
        let (key, value) = keys.next()?;
        let kind = key.strip_suffix("_number")?;
        let id = value.as_u64()?;
        let pos = (
            seen_get(entity, "row")?.as_u64()?,
            seen_get(entity, "col")?.as_u64()?,
        );
        // A second original for the same id means a different payload, even
        // if only an event pointer changed. Do not merge across that change.
        if id == 0
            || keys.next().is_some()
            || !ids.insert(id)
            || !positions.insert(pos)
            || entity
                .iter()
                .any(|(_, v)| matches!(v, SeenVal::Obj(_) | SeenVal::Arr(_)))
        {
            return None;
        }
        let tagged = obs.timeline.is_some();
        let scope = (obs.timeline, part.clone(), list.clone(), key.clone());
        if collection.get_or_insert_with(|| scope.clone()) != &scope {
            return None;
        }
        // A sibling pointer must identify this same subject and contain no
        // additional information. Reject unrelated events or other lists.
        for (field, v) in fields {
            if field == list {
                continue;
            }
            let SeenVal::Obj(pointer) = v else {
                return None;
            };
            if seen_get(pointer, key) != Some(value)
                || !pointer.iter().all(|(k, v)| seen_get(entity, k) == Some(v))
            {
                return None;
            }
        }
        last[i] = Some(i);
        visit(Sighting {
            index: i,
            rev,
            tagged,
            part,
            list,
            kind,
            id,
            pos,
            fields: entity,
        })?;
    }
    Some((previous, last))
}

fn mask(records: &[String], left: &str, right: Option<&str>) -> Option<Vec<bool>> {
    let mut found = [false, right.is_none()];
    let (_, last) = inspect(records, |row| {
        found[0] |= row.matches(left);
        found[1] |= right.is_some_and(|s| row.matches(s));
        Some(())
    })?;
    let mut keep = vec![false; records.len()];
    for (first, end) in last.into_iter().enumerate() {
        if let Some(end) = end {
            keep[first] = true;
            keep[end] = true;
        }
    }
    (found == [true, true]).then_some(keep)
}

pub(in crate::provider::session) fn compact_placements(records: &mut Vec<String>, query: &str) {
    if records.len() < 3 || query.len() > 192 {
        return;
    }
    let q = query.trim().to_ascii_lowercase();
    let Some((left, right)) = subjects(&q) else {
        return;
    };
    if let Some(keep) = mask(records, left, right) {
        let mut flags = keep.into_iter();
        records.retain(|_| flags.next().expect("one decision per row"));
    }
}

#[cfg(test)]
#[path = "memory_placements_tests.rs"]
mod tests;
