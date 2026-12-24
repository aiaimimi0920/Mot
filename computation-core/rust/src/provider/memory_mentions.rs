//! Literal mentions shared by recall anchors and planner evidence bindings.

// Recognize a request for identity, not the identity itself. The description
// may be a synonym; never turn a failed text match into negative evidence.
pub(super) fn observed_identity_question(query: &str) -> bool {
    if query.len() > 192 {
        return false;
    }
    let q = query.trim();
    let Some(rest) = ["只根据", "只按", "只看"]
        .iter()
        .find_map(|p| q.strip_prefix(p))
    else {
        return false;
    };
    let Some(question) = rest
        .strip_prefix("已经")
        .unwrap_or(rest)
        .strip_prefix("见过的牌，")
    else {
        return false;
    };
    let Some((body, tail)) = question.split_once(['?', '？']) else {
        return false;
    };
    if !matches!(
        tail,
        "" | "不要翻牌，只答编号数字或未知。" | "不要操作，只答编号数字或未知。"
    ) {
        return false;
    }
    let Some(label) = body
        .strip_prefix("哪张是")
        .or_else(|| body.strip_prefix("哪一张是"))
    else {
        return false;
    };
    let label = label.strip_suffix("图案").unwrap_or(label);
    (2..=4).contains(&label.chars().count())
        && label.chars().all(|c| matches!(c, '\u{3400}'..='\u{9fff}'))
        && !label.contains([
            '和', '与', '或', '第', '次', '先', '后', '最', '再', '翻', '开', '选', '找', '的',
            '几', '遍', '回', '过', '被', '又', '曾',
        ])
        && !label.contains("出现")
        && !label.contains("重复")
}

// Two complete position requests, including an elliptical follow-up. Do not
// turn a general semicolon, an action or a longer list into an ordered lookup.
pub(super) fn position_pair(query: &str) -> Option<(&str, &str)> {
    if query.len() > 192 {
        return None;
    }
    let q = query.trim().strip_suffix(['?', '？'])?;
    let subject = |s: &str| {
        (2..=8).contains(&s.chars().count())
            && s.chars().all(|c| matches!(c, '\u{3400}'..='\u{9fff}'))
            && !s.contains(['和', '与', '第'])
    };
    let suffixes = ["在什么位置", "在哪里", "在哪张", "在哪", "是几号"];
    let (left, right) = if let Some((first, next)) = q.split_once(['；', ';']) {
        (
            suffixes.iter().find_map(|s| first.trim().strip_suffix(s))?,
            next.trim().strip_suffix('呢')?,
        )
    } else {
        let pair = suffixes.iter().find_map(|s| q.strip_suffix(s))?;
        pair.strip_suffix("分别")
            .unwrap_or(pair)
            .split_once(['和', '与', '、'])?
    };
    let (left, right) = (left.trim(), right.trim());
    (left != right && subject(left) && subject(right)).then_some((left, right))
}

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
