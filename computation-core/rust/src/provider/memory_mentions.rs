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
        offsets(self.query, term).find(|&start| self.covering_end[start] < start + term.len())
    }
}

fn offsets<'a>(query: &'a str, term: &'a str) -> impl Iterator<Item = usize> + 'a {
    // ASCII identifiers and words have explicit boundaries. Other scripts
    // can appear without separators, so only check the ASCII edges.
    let word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    query.match_indices(term).filter_map(move |(start, hit)| {
        let end = start + hit.len();
        let boundary = |neighbor: Option<char>, edge: Option<char>| {
            !edge.is_some_and(word) || !neighbor.is_some_and(word)
        };
        (!hit.is_empty()
            && boundary(query[..start].chars().next_back(), hit.chars().next())
            && boundary(query[end..].chars().next(), hit.chars().next_back()))
        .then_some(start)
    })
}
