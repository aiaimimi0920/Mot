//! Current, author-displayed upper bounds. This is a veto on an existing
//! proposal, not a way to discover an action, grant permission or prove a win.
use super::{Frame, Status, Value};
use crate::short_str::KeyStr;
use std::{
    ops::{Deref, DerefMut},
    sync::Arc,
};

const MAX_CHECKS: usize = 8;
const INLINE_CHOICES: usize = 4;

type ChoiceEntry = (KeyStr, [Changes; MAX_CHECKS]);

#[derive(Clone, Debug)]
enum PanelChoices {
    Inline([ChoiceEntry; INLINE_CHOICES], u8),
    Heap(Vec<ChoiceEntry>),
}

impl PanelChoices {
    #[inline]
    fn with_capacity(cap: usize) -> Self {
        if cap <= INLINE_CHOICES {
            Self::Inline(std::array::from_fn(|_| Default::default()), 0)
        } else {
            Self::Heap(Vec::with_capacity(cap))
        }
    }

    #[inline]
    fn push(&mut self, entry: ChoiceEntry) {
        match self {
            Self::Inline(buf, len) => {
                let n = usize::from(*len);
                if n < INLINE_CHOICES {
                    buf[n] = entry;
                    *len += 1;
                } else {
                    let mut v = Vec::with_capacity(INLINE_CHOICES * 2);
                    for slot in &mut buf[..n] {
                        v.push(std::mem::take(slot));
                    }
                    v.push(entry);
                    *self = Self::Heap(v);
                }
            }
            Self::Heap(v) => v.push(entry),
        }
    }
}

impl Deref for PanelChoices {
    type Target = [ChoiceEntry];

    #[inline]
    fn deref(&self) -> &[ChoiceEntry] {
        match self {
            Self::Inline(buf, len) => &buf[..usize::from(*len)],
            Self::Heap(v) => v.as_slice(),
        }
    }
}

impl DerefMut for PanelChoices {
    #[inline]
    fn deref_mut(&mut self) -> &mut [ChoiceEntry] {
        match self {
            Self::Inline(buf, len) => &mut buf[..usize::from(*len)],
            Self::Heap(v) => v.as_mut_slice(),
        }
    }
}

impl PartialEq for PanelChoices {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.deref() == other.deref()
    }
}

impl Eq for PanelChoices {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Preview {
    Absent,
    Incomplete,
    Published(Arc<Panel>),
}

pub(crate) enum Review {
    Absent,
    Invalid,
    ConflictingLimit,
    UnknownChange,
    Exceeded { at_end: bool, value: i64, max: i64 },
    Within { at_end: bool, value: i64, max: i64 },
    AllWithin(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Panel {
    // Canonically sorted by gauge name and choice name so semantic snapshot
    // equality ignores wire row order while avoiding nested BTreeMap churn.
    limits: [Option<(KeyStr, Limit)>; MAX_CHECKS],
    limits_len: u8,
    choices: PanelChoices,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Limit {
    start: i64,
    max: i64,
    at_end: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Changes {
    action: StepChange,
    end: StepChange,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum StepChange {
    #[default]
    Missing,
    Add(i64),
    Set(i64),
}

impl StepChange {
    #[inline]
    fn is_some(self) -> bool {
        !matches!(self, Self::Missing)
    }

    #[inline]
    fn apply(self, n: i64) -> Option<i64> {
        match self {
            Self::Missing => None,
            Self::Add(d) => n.checked_add(d),
            Self::Set(v) => Some(v),
        }
    }
}

fn phase(row: &Value) -> Option<bool> {
    match row["phase"].as_str()? {
        "action" => Some(false),
        "end" => Some(true),
        _ => None,
    }
}

impl Preview {
    pub(super) fn project(f: &Frame, trial: &Value, wire: &Value) -> Self {
        let Some(raw) = wire.get("visible_effects") else {
            return Self::Absent;
        };
        match Panel::parse(f, trial, raw) {
            Some(p) => Self::Published(Arc::new(p)),
            None => Self::Incomplete,
        }
    }

    // Missing panel: keep the legacy advice and its caveats. Missing data
    // *within* a panel: no all-clear, and no retry through first-menu fallback.
    pub(crate) fn review(
        &self,
        choice: &str,
        required: impl FnOnce() -> Option<(&'static str, i64)>,
    ) -> Review {
        let panel = match self {
            Self::Absent => return Review::Absent,
            Self::Incomplete => return Review::Invalid,
            Self::Published(panel) => panel,
        };
        let lim_slice = &panel.limits[..usize::from(panel.limits_len)];
        if required().is_some_and(|(key, cap)| {
            lim_slice
                .iter()
                .flatten()
                .find(|(k, _)| k.as_str() == key)
                .map(|(_, g)| g.max)
                != Some(cap)
        }) {
            return Review::ConflictingLimit;
        }
        let Ok(c_idx) = panel
            .choices
            .binary_search_by(|(name, _)| name.as_str().cmp(choice))
        else {
            return Review::UnknownChange;
        };
        let row_changes = &panel.choices[c_idx].1;
        for (g_idx, (_, limit)) in lim_slice.iter().flatten().enumerate() {
            let pair = row_changes[g_idx];
            let value = pair.action.apply(limit.start).and_then(|after| {
                if limit.at_end {
                    pair.end.apply(after)
                } else {
                    Some(after)
                }
            });
            let Some(value) = value else {
                return Review::UnknownChange;
            };
            let Limit { max, at_end, .. } = *limit;
            if value > max {
                return Review::Exceeded { at_end, value, max };
            }
            if lim_slice.len() == 1 {
                return Review::Within { at_end, value, max };
            }
        }
        Review::AllWithin(lim_slice.len())
    }
}

impl Panel {
    fn parse(f: &Frame, trial: &Value, raw: &Value) -> Option<Self> {
        let checks = raw["checks"].as_array()?;
        let changes = raw["changes"].as_array()?;
        if raw.as_object()?.len() != 4
            || raw["kind"] != "gauge_caps_v1"
            || raw["for_turn"].as_u64()? != f.turn
            || f.status != Status::Playing
            || trial["remaining"].as_u64()? == 0
            || !(1..=MAX_CHECKS).contains(&checks.len())
            || !(1..=128).contains(&changes.len())
        {
            return None;
        }
        let mut limits: [Option<(KeyStr, Limit)>; MAX_CHECKS] = Default::default();
        let mut limits_len = 0usize;
        for row in checks {
            let obj = row.as_object()?;
            if obj.len() != 4 {
                return None;
            }
            let key = obj.get("gauge")?.as_str()?;
            let limit = Limit {
                start: obj.get("start")?.as_i64()?,
                max: obj.get("max")?.as_i64()?,
                at_end: phase(row)?,
            };
            // Cross-check against the *filtered* public numeric projection.
            if key.is_empty()
                || trial["state"][key].as_i64()? != limit.start
                || limits[..limits_len]
                    .iter()
                    .flatten()
                    .any(|(k, _)| k.as_str() == key)
            {
                return None;
            }
            limits[limits_len] = Some((KeyStr::from_str(key), limit));
            limits_len += 1;
        }
        limits[..limits_len]
            .sort_unstable_by(|a, b| a.as_ref().unwrap().0.cmp(&b.as_ref().unwrap().0));

        let mut choices = PanelChoices::with_capacity(f.legal.len().min(changes.len()));
        for row in changes {
            let obj = row.as_object()?;
            if obj.len() != 4 {
                return None;
            }
            let mut name_opt: Option<&str> = None;
            let mut key_opt: Option<&str> = None;
            let mut at_end_opt: Option<bool> = None;
            let mut change = StepChange::Missing;
            for (k, v) in obj {
                match k.as_str() {
                    "choice" => name_opt = Some(v.as_str()?),
                    "gauge" => key_opt = Some(v.as_str()?),
                    "phase" => {
                        at_end_opt = Some(match v.as_str()? {
                            "action" => false,
                            "end" => true,
                            _ => return None,
                        });
                    }
                    "delta" => {
                        if change.is_some() {
                            return None;
                        }
                        change = StepChange::Add(v.as_i64()?);
                    }
                    "set_to" => {
                        if change.is_some() {
                            return None;
                        }
                        change = StepChange::Set(v.as_i64()?);
                    }
                    _ => return None,
                }
            }
            if !change.is_some() {
                return None;
            }
            let (name, key, at_end) = (name_opt?, key_opt?, at_end_opt?);
            if !f.legal.iter().any(|a| a == name) {
                return None;
            }
            let g_idx = limits[..limits_len]
                .iter()
                .flatten()
                .position(|(k, _)| k.as_str() == key)?;
            let pair = if let Some((_, arr)) = choices.iter_mut().find(|(c, _)| c.as_str() == name)
            {
                &mut arr[g_idx]
            } else {
                choices.push((KeyStr::from_str(name), [Changes::default(); MAX_CHECKS]));
                &mut choices.last_mut().expect("pushed choice").1[g_idx]
            };
            let slot = if at_end {
                &mut pair.end
            } else {
                &mut pair.action
            };
            if slot.is_some() {
                return None;
            }
            *slot = change;
        }
        choices.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        Some(Self {
            limits,
            limits_len: limits_len as u8,
            choices,
        })
    }
}
