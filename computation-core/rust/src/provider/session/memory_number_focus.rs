//! A display ordinal can name one member of a public, numbered collection.
//! Missing evidence is not a claim about whether an object exists in the world.
use super::super::{Coverage, FocusedRows, MAX_BYTES, RECENT_RECORDS};
use super::{lookup_rows, members, numbered, request, scope_for, Lookup, Member, Noun, Target};
use crate::provider::memory_observation::{entity_identity, SeenVal};
use request::{EpochReadings, Followup, Span};
use serde_json::Value;

enum Question<'a> {
    Number(u64, &'a str),
    Position(&'static str, Option<Noun<'a>>),
    Comparison,
    Latest(Target<'a>, Target<'a>),
    Endpoints(&'a EpochReadings<'a>),
    Followup(&'a [String], Followup<'a>),
}

fn names_type(requested: &str, noun: &str) -> bool {
    requested == noun || (matches!(requested, "箱" | "箱子") && noun.ends_with('箱'))
}

fn position_id(items: &[Value], pos: &str) -> Option<u64> {
    let mut found = None;
    for (i, item) in items.iter().enumerate() {
        let side = item["position"].as_str()?;
        if !matches!(side, "left" | "center" | "right") {
            return None;
        }
        if side == pos && found.replace(i as u64 + 1).is_some() {
            return None;
        }
    }
    found
}

fn public_id(items: &[Value], noun: &str, target: &Target<'_>) -> Option<u64> {
    match *target {
        Target::Number(id, name)
            if id <= items.len() as u64 && (name.is_empty() || names_type(name, noun)) =>
        {
            Some(id)
        }
        Target::Position(pos, None) => position_id(items, pos),
        Target::Position(pos, Some(Noun::DisplayLabel(name))) if names_type(name, noun) => {
            position_id(items, pos)
        }
        _ => None,
    }
}

enum Measurements {
    Latest([u64; 2]),
    Endpoints(u64, Span),
    Compared([u64; 2], Span),
}

// A later partial delta is not a replacement for an earlier measurement.
// Require a common, populated scalar schema; never translate a field name
// or generate an answer. The original rows stay in chronological order.
fn measurement_rows(
    records: &[String],
    rows: &[Member<'_>],
    observations: &[lookup_rows::Parsed<'_>],
    selection: Measurements,
    key: &str,
) -> Option<Vec<String>> {
    let mut indices = [None; 2];
    let ids = match &selection {
        Measurements::Latest(ids) | Measurements::Compared(ids, _) => ids.as_slice(),
        Measurements::Endpoints(id, _) => std::slice::from_ref(id),
    };
    let first = rows.iter().find(|row| ids.contains(&row.id))?.entity;
    if !first
        .iter()
        .any(|(k, v)| k != key && matches!(v, SeenVal::Num(_)))
    {
        return None;
    }
    for (i, row) in rows.iter().enumerate() {
        let Some(slot) = ids.iter().position(|&id| id == row.id) else {
            continue;
        };
        match selection {
            Measurements::Endpoints(_, Span::FirstLast) => {
                indices[0].get_or_insert(i);
                indices[1] = Some(i);
            }
            Measurements::Endpoints(_, Span::Recent(_)) | Measurements::Compared(_, _) => {}
            Measurements::Latest(_) => indices[slot] = Some(i),
        }
        // Repeated bodies share validation, never their revision or slot.
        if matches!(observations[i], lookup_rows::Parsed::Repeat { .. }) {
            continue;
        }
        if first.len() != row.entity.len()
            || first.iter().zip(row.entity).any(|((key, a), (name, b))| {
                key != name
                    || std::mem::discriminant(a) != std::mem::discriminant(b)
                    || matches!(b, SeenVal::Null)
                    || b.as_str().is_some_and(|s| s.trim().is_empty())
            })
        {
            return None;
        }
    }
    if let Measurements::Endpoints(_, Span::Recent(n))
    | Measurements::Compared(_, Span::Recent(n)) = selection
    {
        // Fill backwards with independent quotas: keep revision order without
        // letting a frequently seen member crowd out the other one.
        let mut newest = [0; 6];
        let indices = newest.get_mut(..n * ids.len())?;
        let mut remaining = [n; 2];
        let mut selected = rows.iter().enumerate().rev().filter_map(|(i, row)| {
            let slot = ids.iter().position(|&id| id == row.id)?;
            remaining[slot] = remaining[slot].checked_sub(1)?;
            Some(i)
        });
        for slot in indices.iter_mut().rev() {
            *slot = selected.next()?;
        }
        return Some(indices.iter().map(|&i| records[i].clone()).collect());
    }
    let mut indices = [indices[0]?, indices[1]?];
    if indices[0] == indices[1] {
        return None;
    }
    indices.sort_unstable();
    Some(indices.into_iter().map(|i| records[i].clone()).collect())
}

fn followup_id(
    items: &[Value],
    noun: &str,
    previous: &[String],
    next: Followup<'_>,
) -> Option<u64> {
    if matches!(next, Followup::Other) && items.len() != 2 {
        return None;
    }
    let (first, rest) = previous.split_first()?;
    let (mut id, name) = request::number_question(first)?;
    if !names_type(name, noun) {
        return None;
    }
    // Resolve every hop against this same public board. Only the final target
    // may be missing; an absent intermediate cannot identify "the other one".
    for hop in rest
        .iter()
        .map(|q| request::followup(q))
        .chain([Some(next)])
    {
        if id > items.len() as u64 {
            return None;
        }
        id = match hop? {
            Followup::Number(n, requested)
                if requested.is_empty() || names_type(requested, noun) =>
            {
                n
            }
            Followup::Side(pos) => position_id(items, pos)?,
            Followup::Other if items.len() == 2 => 3 - id,
            _ => return None,
        };
    }
    Some(id)
}

pub(in crate::provider::session) fn focused_endpoints(
    records: &[String],
    pair: &EpochReadings<'_>,
    context: &Value,
    epoch: u64,
) -> Option<FocusedRows> {
    focus(records, Question::Endpoints(pair), context, epoch)
}

pub(in crate::provider::session) fn focused_followup(
    records: &[String],
    previous: &[String],
    next: Followup<'_>,
    context: &Value,
    epoch: u64,
) -> Option<FocusedRows> {
    focus(records, Question::Followup(previous, next), context, epoch)
}

pub(in crate::provider::session) fn focused_number(
    records: &[String],
    query: &str,
    context: &Value,
    epoch: u64,
) -> Option<FocusedRows> {
    let question = if let Some((a, b)) = request::latest_pair(query) {
        Question::Latest(a, b)
    } else if let Some((id, name)) = request::number_question(query) {
        Question::Number(id, name)
    } else if request::value_comparison(query) {
        Question::Comparison
    } else if let Some((pos, name)) = request::position_question(query) {
        Question::Position(pos, name)
    } else {
        return None;
    };
    focus(records, question, context, epoch)
}

fn focus(
    records: &[String],
    question: Question<'_>,
    context: &Value,
    epoch: u64,
) -> Option<FocusedRows> {
    let [timeline] = context["allowed_timeline_tags"].as_array()?.as_slice() else {
        return None;
    };
    let state = context["state_brief"].as_object()?;
    if epoch == 0
        || context["epoch"].as_u64()? != epoch
        || context["rev"].as_u64()? == 0
        || state.len() != 1
    {
        return None;
    }
    // Reject ambiguity from the public projection before decoding a long
    // history that would otherwise have to be parsed again by normal ranking.
    let (part, module) = state.iter().next()?;
    let module = module.as_object()?;
    let mut arrays = module.iter().filter_map(|(k, v)| Some((k, v.as_array()?)));
    let (list, items) = arrays.next()?;
    if items.len() > 128 || arrays.next().is_some() || module.values().any(Value::is_object) {
        return None;
    }
    let (_, noun) = numbered(items.first()?["label"].as_str()?)?;
    // A short generic container noun is usable only with one homogeneous
    // display type. No translation table or guess from the module name.
    if noun.is_empty() {
        return None;
    }
    let mut required_kind = None;
    let mut measurements = None;
    let target = match question {
        Question::Comparison => None,
        Question::Latest(a, b) => {
            let ids = [public_id(items, noun, &a)?, public_id(items, noun, &b)?];
            if ids[0] == ids[1] {
                return None;
            }
            measurements = Some(Measurements::Latest(ids));
            None
        }
        Question::Endpoints(pair) => {
            let id = public_id(items, noun, &pair.target)?;
            measurements = Some(if let Some(other) = &pair.other {
                let other = public_id(items, noun, other)?;
                if id == other {
                    return None;
                }
                Measurements::Compared([id, other], pair.span)
            } else {
                Measurements::Endpoints(id, pair.span)
            });
            None
        }
        Question::Number(id, name) if names_type(name, noun) => Some(id),
        Question::Position(pos, name) => {
            match name {
                Some(Noun::DisplayLabel(n)) if !names_type(n, noun) => return None,
                Some(Noun::IdentityField(n)) => required_kind = Some(n),
                _ => {}
            }
            Some(position_id(items, pos)?)
        }
        Question::Followup(previous, next) => Some(followup_id(items, noun, previous, next)?),
        _ => return None,
    };
    let observations: Vec<_> = lookup_rows::parse(records).collect();
    let (collection, rows) = members(&observations)?;
    let kind = collection.key.strip_suffix("_number")?;
    if timeline.as_str()?.trim() != collection.timeline
        || collection.part != part
        || collection.list != list
        || required_kind.is_some_and(|name| name != kind)
    {
        return None;
    }
    for (i, item) in items.iter().enumerate() {
        let number = i as u64 + 1;
        let fields = item.as_object()?;
        if item.get(collection.key)?.as_u64()? != number
            || numbered(item["label"].as_str()?)? != (number, noun)
            || item.get("position").is_some_and(|v| !v.is_string())
            || fields.iter().any(|(k, v)| {
                v.is_object() || v.is_array() || (k != collection.key && entity_identity(k, v))
            })
        {
            return None;
        }
    }
    // An old identifier outside the current list, a rename, or a move may
    // explain the question. Keep the normal ranking path in all such cases.
    for (row, observation) in rows.iter().zip(&observations) {
        if matches!(observation, lookup_rows::Parsed::Repeat { .. }) {
            continue;
        }
        let item = items.get(usize::try_from(row.id - 1).ok()?)?;
        if row.numbered_name != Some(noun) || row.position != item["position"].as_str() {
            return None;
        }
    }
    if let Some(selection) = measurements {
        let coverage = match selection {
            Measurements::Endpoints(_, span) | Measurements::Compared(_, span) => {
                if observations.last()?.revision()? > context["rev"].as_u64()? {
                    return None;
                }
                // A later start can establish the last N sightings, never
                // the first since the initial projection (revision 1).
                match (span, observations.first()?.revision()?) {
                    (Span::FirstLast, 2) => Coverage::FullEpoch,
                    (Span::Recent(_), 2..) => Coverage::RecentSeries,
                    _ => return None,
                }
            }
            Measurements::Latest(_) => Coverage::NumberedCollection,
        };
        // Up to six strict observations (at most 2 KiB each) fit the recent lane.
        return Some(FocusedRows {
            rows: measurement_rows(records, &rows, &observations, selection, collection.key)?,
            coverage,
        });
    }
    let mut selected = Vec::new();
    let lookup = match target {
        None => Some(Lookup::All(noun)),
        Some(id) if rows.iter().any(|row| row.id == id) => Some(Lookup::One {
            target: Target::Number(id, noun),
            compact: true,
        }),
        Some(_) => None,
    };
    if let Some(lookup) = lookup {
        let scope = scope_for(lookup, &rows, kind)?;
        let mut remaining = MAX_BYTES;
        for (record, keep) in records.iter().zip(scope.keep) {
            if keep {
                if selected.len() == RECENT_RECORDS {
                    return None;
                }
                remaining = remaining.checked_sub(record.len())?;
                selected.push(record.clone());
            }
        }
    }
    Some(FocusedRows {
        rows: selected,
        coverage: Coverage::NumberedCollection,
    })
}
