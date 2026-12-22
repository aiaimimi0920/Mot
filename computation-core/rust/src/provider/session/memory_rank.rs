use crate::fx::FxHashMap;
use std::collections::HashSet;

type Terms = HashSet<String>;

#[cfg(test)]
#[path = "memory_lexical_tests.rs"]
mod tests;

#[inline]
fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0x20000..=0x2fa1f)
}

fn prefix(text: &str, chars: usize) -> &str {
    if text.len() <= chars {
        return text;
    }
    text.char_indices()
        .nth(chars)
        .map_or(text, |(end, _)| &text[..end])
}

fn visit_tokens(
    text: &str,
    char_limit: usize,
    token_limit: usize,
    word: &mut String,
    mut on_token: impl FnMut(&str),
) -> usize {
    let text = prefix(text, char_limit);
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut count = 0;
    while i < bytes.len() && count < token_limit {
        let start = i;
        let mut fold = false;
        while i < bytes.len() {
            let b = bytes[i];
            if b.is_ascii() {
                if !(b.is_ascii_alphanumeric() || b == b'_') {
                    break;
                }
                fold |= b.is_ascii_uppercase();
                i += 1;
            } else {
                let c = text[i..].chars().next().unwrap();
                if is_cjk(c) || !c.is_alphanumeric() {
                    break;
                }
                fold = true;
                i += c.len_utf8();
            }
        }
        if start != i {
            let raw = &text[start..i];
            if fold {
                word.clear();
                if raw.is_ascii() {
                    word.push_str(raw);
                    word.make_ascii_lowercase();
                } else {
                    word.extend(raw.chars().flat_map(char::to_lowercase));
                }
                on_token(word);
            } else {
                on_token(raw);
            }
            count += 1;
            if i == bytes.len() || count == token_limit {
                break;
            }
        }
        if bytes[i].is_ascii() {
            i += 1;
            continue;
        }
        let first = text[i..].chars().next().unwrap();
        let mut previous = i;
        i += first.len_utf8();
        if !is_cjk(first) {
            continue;
        }
        // Adjacent Han scalars already form a contiguous UTF-8 slice. Borrow
        // that slice, including when a supplementary character spans four bytes.
        let first_end = i;
        for next in text[first_end..].chars() {
            if !is_cjk(next) {
                break;
            }
            let end = i + next.len_utf8();
            on_token(&text[previous..end]);
            count += 1;
            if count == token_limit {
                return count;
            }
            previous = i;
            i = end;
        }
        if i == first_end {
            on_token(&text[previous..i]);
            count += 1;
        }
    }
    count
}

#[cfg(test)]
pub(super) fn tokens(text: &str, char_limit: usize, token_limit: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    visit_tokens(text, char_limit, token_limit, &mut word, |tok| {
        out.push(tok.to_owned());
    });
    out
}

pub(super) fn query_terms(query: &str) -> Terms {
    let mut terms = HashSet::new();
    visit_tokens(query, 2048, 2048, &mut String::new(), |term| {
        if terms.len() < 128 && !terms.contains(term) {
            terms.insert(term.to_owned());
        }
    });
    terms
}

pub(super) struct QueryRoutes {
    pub terms: Vec<Terms>,
    pub clause_count: usize,
}

pub(super) fn query_routes(primary: &str, reference_state: &str) -> QueryRoutes {
    let primary = prefix(primary, 2048);
    let mut routes = vec![query_terms(primary)];
    // Split multi-intent prompts without letting a verbose clause dominate
    // every original term. Cap each alternate route and count.
    let separators = ['，', '。', '；', ',', ';', '?', '？', '\n'];
    let clauses = primary.trim_matches(separators);
    if clauses.contains(separators) {
        for clause in clauses
            .split(separators)
            .map(query_terms)
            .filter(|terms| terms.len() >= 2)
            .take(2)
        {
            if !routes.contains(&clause) {
                routes.push(clause);
            }
        }
    }
    let clause_count = routes.len() - 1;
    let primary_refers_to_state = [
        "刚才那个",
        "刚才那",
        "就是它",
        "用它",
        "拿它",
        "那个",
        "这件",
        "这个",
        "那把",
        "这张",
        "那张",
        "这位",
        "那位",
    ]
    .iter()
    .any(|marker| primary.contains(marker))
        || ["this", "that", "it"]
            .iter()
            .any(|term| routes[0].contains(*term));
    if primary_refers_to_state && !reference_state.is_empty() {
        let terms = query_terms(reference_state);
        if !terms.is_empty() && !routes.contains(&terms) {
            routes.push(terms);
        }
    }
    QueryRoutes {
        terms: routes,
        clause_count,
    }
}

#[cfg(test)]
pub(super) fn lexical(
    records: &[String],
    routes: &[Terms],
    clause_count: usize,
) -> (Vec<Vec<usize>>, Vec<usize>) {
    lexical_by(records.len(), |i| records[i].as_str(), routes, clause_count)
}

// Most Han tokens share a handful of UTF-8 lead bytes. Use the tail as
// a second cheap discriminator; collisions still require an exact map hit.
#[inline]
fn token_edges(term: &str) -> (usize, u64) {
    let bytes = term.as_bytes();
    (bytes[0] as usize, 1u64 << (bytes[bytes.len() - 1] & 63))
}

pub(super) fn lexical_by<'a>(
    doc_count: usize,
    doc_at: impl Fn(usize) -> &'a str,
    routes: &[Terms],
    clause_count: usize,
) -> (Vec<Vec<usize>>, Vec<usize>) {
    let mut unique_terms: Vec<&str> = routes.iter().flatten().map(String::as_str).collect();
    unique_terms.sort_unstable();
    unique_terms.dedup();
    if unique_terms.is_empty() || doc_count == 0 {
        return (Vec::new(), Vec::new());
    }
    let num_terms = unique_terms.len();
    let mut term_to_id = FxHashMap::with_capacity_and_hasher(num_terms, Default::default());
    let mut edges = [0u64; 256];
    let mut min_len = usize::MAX;
    let mut max_len = 0usize;
    for (idx, &term) in unique_terms.iter().enumerate() {
        term_to_id.insert(term, idx as u32);
        let (first, tail) = token_edges(term);
        edges[first] |= tail;
        min_len = min_len.min(term.len());
        max_len = max_len.max(term.len());
    }

    let mut df = vec![0usize; num_terms];
    let mut seen_stamp = vec![0u32; num_terms];
    let mut pos_in_doc = vec![0u32; num_terms];
    let mut word_buf = String::with_capacity(64);
    let mut total_tokens = 0usize;
    let mut postings: Vec<(u32, u32)> = Vec::with_capacity(doc_count * 2);
    let mut doc_meta: Vec<(usize, u32, u32)> = Vec::with_capacity(doc_count);

    for doc_idx in 0..doc_count {
        let text = doc_at(doc_idx);
        let stamp = (doc_idx + 1) as u32;
        let start = postings.len();
        let n = visit_tokens(text, 4096, 512, &mut word_buf, |tok| {
            let len = tok.len();
            if len < min_len || len > max_len {
                return;
            }
            let (first, tail) = token_edges(tok);
            if edges[first] & tail == 0 {
                return;
            }
            if let Some(&tid) = term_to_id.get(tok) {
                let idx = tid as usize;
                if seen_stamp[idx] == stamp {
                    postings[pos_in_doc[idx] as usize].1 += 1;
                } else {
                    seen_stamp[idx] = stamp;
                    pos_in_doc[idx] = postings.len() as u32;
                    postings.push((tid, 1));
                    df[idx] += 1;
                }
            }
        });
        // `term_id` is assigned in lexicographical `&str` order, so sorting by
        // `tid` preserves the exact IEEE-754 summation order `a.0.cmp(&b.0)`.
        postings[start..].sort_unstable_by_key(|&(tid, _)| tid);
        total_tokens += n;
        doc_meta.push((n, start as u32, postings.len() as u32));
    }

    let doc_count_f = doc_count as f64;
    let average = (total_tokens as f64 / doc_count_f).max(1.0);
    let idfs: Vec<f64> = df
        .iter()
        .map(|&d| {
            let d = d as f64;
            (1.0 + (doc_count_f - d + 0.5) / (d + 0.5)).ln()
        })
        .collect();

    let mask_words = num_terms.div_ceil(64);
    let mut mask_buf = vec![0u64; mask_words];
    let mut anchors = Vec::new();
    let rankings = routes
        .iter()
        .enumerate()
        .map(|(lane, terms)| {
            mask_buf.fill(0);
            for term in terms {
                if let Some(&tid) = term_to_id.get(term.as_str()) {
                    let idx = tid as usize;
                    mask_buf[idx >> 6] |= 1u64 << (idx & 63);
                }
            }
            let mut ranked = Vec::new();
            let is_clause = (1..=clause_count).contains(&lane);
            let strong_at = 2.max(terms.len().div_ceil(2));
            for (index, &(length, start, end)) in doc_meta.iter().enumerate() {
                if start == end {
                    continue;
                }
                let counts = &postings[start as usize..end as usize];
                let mut matched = 0usize;
                let norm = 1.2 * (0.25 + 0.75 * length as f64 / average);
                let mut score = 0.0f64;
                for &(tid, count) in counts {
                    let idx = tid as usize;
                    if (mask_buf[idx >> 6] >> (idx & 63)) & 1 != 0 {
                        matched += 1;
                        let tf = count as f64;
                        score += idfs[idx] * tf * 2.2 / (tf + norm);
                    }
                }
                if score > 0.0 {
                    ranked.push((index, score, matched >= strong_at));
                }
            }
            ranked.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
            if is_clause {
                if let Some(&(anchor, _, _)) = ranked.iter().find(|row| row.2) {
                    if !anchors.contains(&anchor) {
                        anchors.push(anchor);
                    }
                }
            }
            ranked.into_iter().map(|(index, _, _)| index).collect()
        })
        .collect();
    // Only protect separate evidence when at least two clauses actually have
    // different strong matches. Isolated or weak hits reserve no slots.
    if anchors.len() < 2 {
        anchors.clear();
    }
    (rankings, anchors)
}

pub(super) fn fuse<L: AsRef<[usize]>>(
    size: usize,
    lanes: impl IntoIterator<Item = (L, f64)>,
) -> Vec<usize> {
    let mut scores = vec![0.0; size];
    for (lane, weight) in lanes {
        for (rank, &index) in lane.as_ref().iter().enumerate() {
            scores[index] += weight / (60 + 1 + rank) as f64;
        }
    }
    let mut ordered: Vec<_> = (0..size).filter(|&index| scores[index] > 0.0).collect();
    ordered.sort_unstable_by(|&a, &b| scores[b].total_cmp(&scores[a]).then_with(|| b.cmp(&a)));
    ordered
}
