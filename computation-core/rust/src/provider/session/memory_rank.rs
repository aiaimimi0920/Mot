use crate::fx::FxHashMap;
use std::collections::HashSet;

type Terms = HashSet<String>;

#[inline]
fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0x20000..=0x2fa1f)
}

fn visit_tokens(
    text: &str,
    char_limit: usize,
    token_limit: usize,
    word: &mut String,
    mut on_token: impl FnMut(&str),
) -> usize {
    word.clear();
    let mut count = 0usize;
    let mut previous_cjk: Option<char> = None;
    let mut cjk_paired = false;
    let mut cjk_buf = [0u8; 8];
    if text.len() <= char_limit {
        let bytes = text.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if count >= token_limit {
                return count;
            }
            if word.is_empty() && previous_cjk.is_none() && bytes[i] < 0x80 {
                while i < bytes.len()
                    && bytes[i] < 0x80
                    && !(bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_')
                {
                    i += 1;
                }
                if i >= bytes.len() {
                    break;
                }
                if bytes[i] < 0x80 {
                    let start = i;
                    let mut has_upper = false;
                    while i < bytes.len()
                        && bytes[i] < 0x80
                        && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_')
                    {
                        has_upper |= bytes[i].is_ascii_uppercase();
                        i += 1;
                    }
                    if i == bytes.len() || bytes[i] < 0x80 {
                        if !has_upper {
                            on_token(&text[start..i]);
                        } else {
                            for &b in &bytes[start..i] {
                                word.push(b.to_ascii_lowercase() as char);
                            }
                            on_token(word.as_str());
                            word.clear();
                        }
                        count += 1;
                        continue;
                    }
                    for &b in &bytes[start..i] {
                        word.push(b.to_ascii_lowercase() as char);
                    }
                }
            }
            let c = if bytes[i] < 0x80 {
                let ch = bytes[i] as char;
                i += 1;
                ch
            } else {
                let ch = text[i..].chars().next().expect("valid UTF-8 slice");
                i += ch.len_utf8();
                ch
            };
            if is_cjk(c) {
                if !word.is_empty() {
                    on_token(word.as_str());
                    word.clear();
                    count += 1;
                }
                if let Some(previous) = previous_cjk {
                    if count < token_limit {
                        let n1 = previous.encode_utf8(&mut cjk_buf).len();
                        let n2 = c.encode_utf8(&mut cjk_buf[n1..]).len();
                        let bigram =
                            std::str::from_utf8(&cjk_buf[..n1 + n2]).expect("valid CJK UTF-8");
                        on_token(bigram);
                        count += 1;
                    }
                    cjk_paired = true;
                } else {
                    cjk_paired = false;
                }
                previous_cjk = Some(c);
            } else {
                if let Some(solo) = previous_cjk.take() {
                    if !cjk_paired && count < token_limit {
                        let n1 = solo.encode_utf8(&mut cjk_buf).len();
                        let uni = std::str::from_utf8(&cjk_buf[..n1]).expect("valid CJK UTF-8");
                        on_token(uni);
                        count += 1;
                    }
                    cjk_paired = false;
                }
                if c.is_alphanumeric() || c == '_' {
                    if c.is_ascii() {
                        word.push(c.to_ascii_lowercase());
                    } else {
                        word.extend(c.to_lowercase());
                    }
                } else if !word.is_empty() && count < token_limit {
                    on_token(word.as_str());
                    word.clear();
                    count += 1;
                }
            }
        }
        if let Some(solo) = previous_cjk.take() {
            if !cjk_paired && count < token_limit {
                let n1 = solo.encode_utf8(&mut cjk_buf).len();
                let uni = std::str::from_utf8(&cjk_buf[..n1]).expect("valid CJK UTF-8");
                on_token(uni);
                count += 1;
            }
        }
        if !word.is_empty() && count < token_limit {
            on_token(word.as_str());
            word.clear();
            count += 1;
        }
        return count;
    }
    for c in text.chars().take(char_limit).chain(std::iter::once(' ')) {
        if count >= token_limit {
            break;
        }
        if is_cjk(c) {
            if !word.is_empty() {
                on_token(word.as_str());
                word.clear();
                count += 1;
            }
            if let Some(previous) = previous_cjk {
                if count < token_limit {
                    let n1 = previous.encode_utf8(&mut cjk_buf).len();
                    let n2 = c.encode_utf8(&mut cjk_buf[n1..]).len();
                    let bigram = std::str::from_utf8(&cjk_buf[..n1 + n2]).expect("valid CJK UTF-8");
                    on_token(bigram);
                    count += 1;
                }
                cjk_paired = true;
            } else {
                cjk_paired = false;
            }
            previous_cjk = Some(c);
        } else {
            if let Some(solo) = previous_cjk.take() {
                if !cjk_paired && count < token_limit {
                    let n1 = solo.encode_utf8(&mut cjk_buf).len();
                    let uni = std::str::from_utf8(&cjk_buf[..n1]).expect("valid CJK UTF-8");
                    on_token(uni);
                    count += 1;
                }
                cjk_paired = false;
            }
            if c.is_alphanumeric() || c == '_' {
                if c.is_ascii() {
                    word.push(c.to_ascii_lowercase());
                } else {
                    word.extend(c.to_lowercase());
                }
            } else if !word.is_empty() && count < token_limit {
                on_token(word.as_str());
                word.clear();
                count += 1;
            }
        }
    }
    count
}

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
    for term in tokens(query, 2048, 2048) {
        terms.insert(term);
        if terms.len() == 128 {
            break;
        }
    }
    terms
}

pub(super) struct QueryRoutes {
    pub terms: Vec<Terms>,
    pub clause_count: usize,
}

pub(super) fn query_routes(primary: &str, reference_state: &str) -> QueryRoutes {
    let primary: String = primary.chars().take(2048).collect();
    let mut routes = vec![query_terms(&primary)];
    // Split multi-intent prompts without letting a verbose clause dominate
    // every original term. Cap each alternate route and count.
    let separators = ['，', '。', '；', ',', ';', '?', '？', '\n'];
    if primary.contains(separators) {
        for clause in primary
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
    let mut first_bytes = [0u64; 4];
    let mut min_len = usize::MAX;
    let mut max_len = 0usize;
    for (idx, &term) in unique_terms.iter().enumerate() {
        term_to_id.insert(term, idx as u32);
        let b = term.as_bytes()[0];
        first_bytes[usize::from(b >> 6)] |= 1u64 << (b & 63);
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
            let b0 = tok.as_bytes()[0];
            if (first_bytes[usize::from(b0 >> 6)] & (1u64 << (b0 & 63))) == 0 {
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
