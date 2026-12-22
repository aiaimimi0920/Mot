//! Literal mentions shared by recall anchors and planner evidence bindings.

pub(super) struct IndependentMentions<'a> {
    query: &'a str,
    covering_end: Vec<usize>,
}

impl<'a> IndependentMentions<'a> {
    /// Query and terms must already be normalized the same way. Include
    /// ambiguous terms: their ambiguity does not make a nested match separate.
    pub(super) fn new(query: &'a str, terms: impl IntoIterator<Item = impl AsRef<str>>) -> Self {
        let mut covering_end = vec![0; query.len()];
        for term in terms {
            let term = term.as_ref();
            for start in offsets(query, term) {
                covering_end[start] = covering_end[start].max(start + term.len());
            }
        }
        let mut max_end = 0;
        for end in &mut covering_end {
            max_end = max_end.max(*end);
            *end = max_end;
        }
        Self {
            query,
            covering_end,
        }
    }

    pub(super) fn first(&self, term: &str) -> Option<usize> {
        offsets(self.query, term).find(|&start| {
            let end = start + term.len();
            self.covering_end[start] == end && (start == 0 || self.covering_end[start - 1] < end)
        })
    }

    pub(super) fn first_outside_exact(&self, term: &str) -> Option<usize> {
        // The prefix maximum at the last byte includes exact terms starting
        // inside the candidate. Only a wholly disjoint interval is evidence.
        offsets(self.query, term).find(|&start| self.covering_end[start + term.len() - 1] <= start)
    }
}

fn offsets<'a>(query: &'a str, term: &'a str) -> impl Iterator<Item = usize> + 'a {
    // ASCII identifiers and words have explicit boundaries. Other scripts
    // can appear without separators, so only check the ASCII edges.
    let word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    // match_indices skips overlapping hits. A repeated name or a weak cue
    // can start again one character after the rejected occurrence.
    let mut from = 0;
    let first = term.chars().next();
    let last = term.chars().next_back();
    std::iter::from_fn(move || {
        let width = first?.len_utf8();
        let start = from + query[from..].find(term)?;
        from = start + width;
        Some(start)
    })
    .filter(move |&start| {
        let end = start + term.len();
        let boundary = |neighbor: Option<char>, edge: Option<char>| {
            !edge.is_some_and(word) || !neighbor.is_some_and(word)
        };
        boundary(query[..start].chars().next_back(), first)
            && boundary(query[end..].chars().next(), last)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weak_cues_respect_overlapping_exact_hits_and_ascii_edges() {
        let mentions =
            IndependentMentions::new("松松松树 松树 old_keykey key", ["松松", "old_key"]);
        assert_eq!(
            mentions.first_outside_exact("松树"),
            Some("松松松树 ".len())
        );
        assert_eq!(
            mentions.first_outside_exact("key"),
            Some("松松松树 松树 old_keykey ".len())
        );
        assert_eq!(mentions.first_outside_exact(""), None);
        let mentions = IndependentMentions::new("雪松松松", ["雪松"]);
        assert_eq!(mentions.first_outside_exact("松松"), Some("雪松".len()));
    }
}
