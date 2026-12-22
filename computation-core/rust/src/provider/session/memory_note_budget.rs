//! Give direct evidence priority without treating similar model reports as revisions.
use super::{is_assistant_memory_note, MAX_ASSISTANT_NOTES_WITH_EVIDENCE};
use std::borrow::Cow;

#[derive(serde::Deserialize)]
struct Note<'a> {
    #[serde(borrow)]
    assistant_note: Cow<'a, str>,
    #[serde(default, borrow)]
    timeline: Cow<'a, str>,
}

impl Note<'_> {
    fn extends(&self, older: &Self) -> bool {
        // A substring could be negated, name a different entity, or be part
        // of an identifier or measurement. Only fold whole opening clauses.
        let prefix = older.assistant_note.trim();
        self.timeline == older.timeline
            && self
                .assistant_note
                .trim()
                .strip_prefix(prefix)
                .is_some_and(|tail| {
                    tail.starts_with(['，', '；', '。', ';', '\n', '\r'])
                        || tail.starts_with(", ")
                        || tail.starts_with(". ")
                })
            && prefix.chars().nth(3).is_some()
    }
}

pub(super) struct NoteBudget<'a> {
    mixed: bool,
    count: usize,
    kept: Vec<(usize, Note<'a>)>,
}

impl<'a> NoteBudget<'a> {
    pub(super) fn new(mixed: bool) -> Self {
        Self {
            mixed,
            count: 0,
            kept: Vec::new(),
        }
    }

    /// Recent candidates and final selections use separate budgets: a long
    /// draft skipped for byte pressure cannot displace an older fitting note.
    pub(super) fn admit(&mut self, index: usize, text: &'a str) -> bool {
        if !self.mixed || !is_assistant_memory_note(text) {
            return true;
        }
        if self.count == MAX_ASSISTANT_NOTES_WITH_EVIDENCE {
            return false;
        }
        // An opaque report still consumes a slot but cannot suppress others.
        if let Ok(note) = serde_json::from_str::<Note<'a>>(text) {
            // Ranking is not chronological. An older, longer draft cannot
            // stand in for a later correction even if it ranked first.
            if self
                .kept
                .iter()
                .any(|(row, kept)| *row > index && kept.extends(&note))
            {
                return false;
            }
            self.kept.push((index, note));
        }
        self.count += 1;
        true
    }
}
