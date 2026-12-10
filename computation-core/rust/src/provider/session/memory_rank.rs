use std::collections::{HashMap, HashSet};

type Terms = HashSet<String>;

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0x20000..=0x2fa1f)
}

pub(super) fn tokens(text: &str, char_limit: usize, token_limit: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut previous_cjk = None;
    for c in text.chars().take(char_limit).chain(std::iter::once(' ')) {
        if out.len() >= token_limit {
            break;
        }
        if is_cjk(c) {
            if !word.is_empty() {
                out.push(std::mem::take(&mut word));
            }
            if out.len() < token_limit {
                if let Some(previous) = previous_cjk {
                    out.push(format!("{previous}{c}"));
                }
            }
            previous_cjk = Some(c);
        } else {
            previous_cjk = None;
            if c.is_alphanumeric() || c == '_' {
                word.extend(c.to_lowercase());
            } else if !word.is_empty() {
                out.push(std::mem::take(&mut word));
            }
        }
    }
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

pub(super) fn lexical(
    records: &[String],
    routes: &[Terms],
    clause_count: usize,
) -> (Vec<Vec<usize>>, Vec<usize>) {
    let terms: HashSet<_> = routes.iter().flatten().map(String::as_str).collect();
    if terms.is_empty() || records.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let docs: Vec<_> = records
        .iter()
        .map(|text| {
            let words = tokens(text, 4096, 512);
            let n = words.len();
            let mut counts = HashMap::new();
            for word in words {
                if terms.contains(word.as_str()) {
                    *counts.entry(word).or_insert(0usize) += 1;
                }
            }
            let mut counts: Vec<_> = counts.into_iter().collect();
            counts.sort_unstable_by(|a, b| a.0.cmp(&b.0));
            (n, counts)
        })
        .collect();
    let average = (docs.iter().map(|(n, _)| n).sum::<usize>() as f64 / docs.len() as f64).max(1.0);
    let mut frequencies = HashMap::new();
    for (_, words) in &docs {
        for (word, _) in words {
            *frequencies.entry(word.as_str()).or_insert(0usize) += 1;
        }
    }
    let mut anchors = Vec::new();
    let rankings = routes
        .iter()
        .enumerate()
        .map(|(lane, terms)| {
            let mut ranked = Vec::new();
            let is_clause = (1..=clause_count).contains(&lane);
            let strong_at = 2.max(terms.len().div_ceil(2));
            for (index, (length, counts)) in docs.iter().enumerate() {
                let mut matched = 0;
                let score: f64 = counts
                    .iter()
                    .filter(|(term, _)| terms.contains(term))
                    .map(|(term, count)| {
                        matched += 1;
                        let df = frequencies[term.as_str()] as f64;
                        let idf = (1.0 + (docs.len() as f64 - df + 0.5) / (df + 0.5)).ln();
                        let tf = *count as f64;
                        idf * tf * 2.2 / (tf + 1.2 * (0.25 + 0.75 * *length as f64 / average))
                    })
                    .sum();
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

pub(super) fn fuse(size: usize, lanes: impl IntoIterator<Item = (Vec<usize>, f64)>) -> Vec<usize> {
    let mut scores = vec![0.0; size];
    for (lane, weight) in lanes {
        for (rank, index) in lane.into_iter().enumerate() {
            scores[index] += weight / (60 + 1 + rank) as f64;
        }
    }
    let mut ordered: Vec<_> = (0..size).filter(|&index| scores[index] > 0.0).collect();
    ordered.sort_unstable_by(|&a, &b| scores[b].total_cmp(&scores[a]).then_with(|| b.cmp(&a)));
    ordered
}
