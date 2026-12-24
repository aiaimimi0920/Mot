//! Narrow only when the entire authorized history agrees with one public board.
use super::super::{Coverage, FocusedRows, MAX_BYTES, MAX_RECORDS, RECENT_RECORDS};
use super::{inspect, seen_get, FxHashSet, Sighting, NAMES};
use crate::fx::FxHashMap;
use serde_json::Value;

#[path = "memory_placement_query.rs"]
mod query;
use query::{targets, weak_match, Target};

struct Board<'a> {
    positions: FxHashMap<u64, (u64, u64)>,
    open: &'a Value,
    open_id: u64,
}

impl<'a> Board<'a> {
    fn read(state: &'a Value, row: &Sighting<'_>) -> Option<Self> {
        let module = state.get(row.part)?;
        let key = format!("{}_number", row.kind);
        let pointer = format!("currently_open_{}", row.kind);
        let anchor = module.get(&pointer)?.as_object()?;
        let items = module.get(row.list)?.as_array()?;
        if items.len() > 128
            || module
                .as_object()?
                .keys()
                .any(|k| k.starts_with("currently_open_") && k != &pointer)
        {
            return None;
        }
        let mut positions = FxHashMap::default();
        let mut occupied = FxHashSet::default();
        let mut revealed = None;
        for item in items {
            let id = item.get(&key)?.as_u64()?;
            let pos = (item["row"].as_u64()?, item["col"].as_u64()?);
            if id == 0 || positions.insert(id, pos).is_some() || !occupied.insert(pos) {
                return None;
            }
            // Hidden entries may establish coordinates only, never identity by name.
            let visible = match item["state"].as_str()? {
                "hidden" => false,
                "revealed" if revealed.is_none() => {
                    revealed = Some((id, item));
                    true
                }
                _ => return None,
            };
            for (field, value) in item.as_object()? {
                if field == &key || matches!(field.as_str(), "row" | "col" | "state") {
                    continue;
                }
                if !visible
                    || !matches!(field.as_str(), "symbol" | "name" | "name_zh" | "label")
                    || value.as_str()?.trim().is_empty()
                {
                    return None;
                }
            }
        }
        let (open_id, open) = revealed?;
        if open["symbol"].as_str()?.trim().is_empty()
            || ![key.as_str(), "row", "col", "symbol"]
                .iter()
                .all(|k| anchor.contains_key(*k))
            || !anchor.iter().all(|(k, v)| open.get(k) == Some(v))
        {
            return None;
        }
        Some(Self {
            positions,
            open,
            open_id,
        })
    }
}

// Return original sightings only, never synthesize a hidden entity.
pub(in crate::provider::session) fn focused_placements(
    records: &[String],
    query: &str,
    context: &Value,
    epoch: u64,
) -> Option<FocusedRows> {
    if epoch == 0
        || context["epoch"].as_u64()? != epoch
        || query.len() > 192
        || context["state_brief"].as_object()?.len() != 1
    {
        return None;
    }
    let q = query.trim().to_ascii_lowercase();
    let (target, right) = targets(&q)?;
    let needs_full_epoch = matches!(target, Target::Opening(_) | Target::ObservedIdentities);
    let mut board = None;
    let mut open_index = None;
    let mut selected = [None, None];
    let mut hints = [false; 2];
    let mut ambiguous = false;
    let (rev, last) = inspect(records, |row| {
        if row.tagged || seen_get(row.fields, "state")?.as_str()? != "revealed" {
            return None;
        }
        if board.is_none() {
            if needs_full_epoch
                && (row.rev != 2
                    || context["state_brief"][row.part]["flips_count"].as_u64()?
                        != records.len() as u64)
            {
                return None;
            }
            board = Some(Board::read(&context["state_brief"], &row)?);
        }
        let board = board.as_ref()?;
        let symbol = seen_get(row.fields, "symbol")?.as_str()?;
        if symbol.trim().is_empty() || board.positions.get(&row.id) != Some(&row.pos) {
            return None;
        }
        let open = row.id == board.open_id;
        let same = board.open["symbol"].as_str()? == symbol;
        if open {
            for key in NAMES {
                if board.open.get(key).and_then(Value::as_str)
                    != seen_get(row.fields, key).and_then(|v| v.as_str())
                {
                    return None;
                }
            }
            open_index = Some(row.index);
        }
        let left = match target {
            Target::ObservedIdentities => return Some(()),
            Target::Opening(n) => {
                // Only the uninterrupted opening after rev 1 is ordinal
                // evidence. A later recurrence cannot substitute for it.
                if row.index < n && (open || row.rev != row.index as u64 + 2) {
                    return None;
                }
                return Some(());
            }
            Target::Named(name) => {
                hints[0] |= weak_match(&row, name);
                row.matches(name)
            }
            Target::Description(name) => {
                // A short description must agree with the anchor but never
                // identifies a hidden target on its own.
                hints[0] |= open
                    && NAMES.iter().any(|key| {
                        seen_get(row.fields, key)
                            .and_then(|v| v.as_str())
                            .is_some_and(|label| label.starts_with(name))
                    });
                false
            }
            Target::Hidden(name) => !open && row.matches(name),
            Target::Other(name) => {
                if name.is_some_and(|n| row.matches(n) != same) {
                    return None;
                }
                !open && same
            }
        };
        hints[1] |= right.is_some_and(|name| weak_match(&row, name));
        for (slot, hit) in selected
            .iter_mut()
            .zip([left, right.is_some_and(|n| row.matches(n))])
        {
            if hit {
                let duplicate = slot.replace(row.index).is_some();
                ambiguous |= open || duplicate;
            }
        }
        Some(())
    })?;
    let open_index = open_index?;
    let current_rev = context["rev"].as_u64()?;
    if rev > current_rev
        || (needs_full_epoch && (rev != current_rev || last[open_index]? + 1 != records.len()))
    {
        return None;
    }
    if let Target::Opening(n) = target {
        // Each requested flip must be an original, not a skipped repeat slot.
        if last.get(..n)?.iter().any(Option::is_none) {
            return None;
        }
        return Some(FocusedRows {
            rows: records[..n].to_vec(),
            coverage: Coverage::FullEpoch,
        });
    }
    let mut indices = Vec::with_capacity(RECENT_RECORDS);
    if matches!(target, Target::ObservedIdentities) {
        // Every distinct payload survives, including homonyms and the open
        // object. Only the revision differs across a validated repeat.
        indices.extend(last.into_iter().flatten());
    } else if ambiguous || selected[0].is_none() || (right.is_some() && selected[1].is_none()) {
        // A hint licenses no exclusion. Avoid general ranking only for long
        // repetitive histories whose *entire* set of endpoints fits locally.
        if records.len() <= MAX_RECORDS
            || (selected[0].is_none() && !hints[0])
            || (right.is_some() && selected[1].is_none() && !hints[1])
        {
            return None;
        }
        for (first, end) in last.into_iter().enumerate() {
            if let Some(end) = end {
                indices.push(first);
                if end != first {
                    indices.push(end);
                }
                if indices.len() > RECENT_RECORDS {
                    return None;
                }
            }
        }
    } else {
        if selected[0] == selected[1] {
            return None;
        }
        for first in selected.into_iter().flatten() {
            indices.extend([first, last[first]?]);
        }
    }
    indices.sort_unstable();
    indices.dedup();
    if indices.len() > RECENT_RECORDS.min(MAX_RECORDS)
        || indices.iter().map(|&i| records[i].len()).sum::<usize>() > MAX_BYTES
    {
        return None;
    }
    Some(FocusedRows {
        rows: indices.into_iter().map(|i| records[i].clone()).collect(),
        coverage: if needs_full_epoch {
            Coverage::FullEpoch
        } else {
            Coverage::Recent
        },
    })
}
