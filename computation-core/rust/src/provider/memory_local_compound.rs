//! A bounded extra search for each explicitly separated request.
use super::rank_unique;

const ANSWER_INSTRUCTION: &str = "Instruct: Retrieve earlier game observations that state the specific action, object, location, or fact asked for. Ignore notes that only share a topic.\nQuery: ";
const LEAD_MARGIN: f64 = 0.06;
const CLUSTER_SPREAD: f64 = 0.025;
const CLUSTER_GAP: f64 = 0.025;
pub(in crate::provider) const MIN_CLAUSE_DOCUMENTS: usize = 24;

pub(in crate::provider) fn query_pair(query: &str) -> Option<[String; 2]> {
    let question_marks = ['?', '？'];
    let query = query.trim();
    let semicolon_delimited = query.contains([';', '；']);
    let [first, second] = if semicolon_delimited {
        exactly_two(query.split([';', '；']))?
    } else {
        exactly_two(query.split_inclusive(question_marks))?
    };
    let [first, second] = [first.trim(), second.trim()];
    let [first_text, second_text] =
        [first, second].map(|clause| clause.trim_end_matches(question_marks).trim_end());
    let substantial = |text: &str| {
        text.chars()
            .filter(|ch| ch.is_alphanumeric())
            .nth(4)
            .is_some()
    };
    if (!semicolon_delimited && !second.ends_with(question_marks))
        || first_text.eq_ignore_ascii_case(second_text)
        || !substantial(first)
        || !substantial(second)
    {
        return None;
    }
    Some([first, second].map(|clause| format!("{ANSWER_INSTRUCTION}{clause}")))
}

fn exactly_two<'a>(mut clauses: impl Iterator<Item = &'a str>) -> Option<[&'a str; 2]> {
    let pair = [clauses.next()?, clauses.next()?];
    clauses.next().is_none().then_some(pair)
}

enum Clause {
    Head(usize),
    Cluster([usize; 3]),
}

fn clause<'a>(
    query: &[f64],
    documents: &[String],
    embedding: impl Fn(&str) -> Option<&'a [f64]>,
) -> Option<Clause> {
    let rank = rank_unique(query, documents, &embedding)?;
    let [first, second, ..] = rank[..] else {
        return None;
    };
    let similarity = |index: usize| {
        embedding(&documents[index])
            .expect("ranked vector was available")
            .iter()
            .zip(query)
            .map(|(a, b)| a * b)
            .sum::<f64>()
    };
    let best = similarity(first);
    if best - similarity(second) >= LEAD_MARGIN {
        return Some(Clause::Head(first));
    }
    let [_, _, third, fourth, ..] = rank[..] else {
        return None;
    };
    let third_score = similarity(third);
    // A close cluster is not a confident result. The selector can spend one
    // spare recent slot if it already has the rest of the cluster and a head
    // for the other question.
    (best - third_score <= CLUSTER_SPREAD && third_score - similarity(fourth) >= CLUSTER_GAP)
        .then_some(Clause::Cluster([first, second, third]))
}

pub(in crate::provider) fn confident_head<'a>(
    query: &[f64],
    documents: &[String],
    embedding: impl Fn(&str) -> Option<&'a [f64]>,
) -> Option<usize> {
    match clause(query, documents, embedding)? {
        Clause::Head(index) => Some(index),
        Clause::Cluster(_) => None,
    }
}

pub(in crate::provider) fn clause_matches<'a>(
    queries: &[impl AsRef<[f64]>],
    documents: &[String],
    embedding: impl Fn(&str) -> Option<&'a [f64]>,
) -> (Vec<usize>, Option<[usize; 3]>) {
    let mut heads = Vec::new();
    let mut cluster = None;
    for query in queries {
        match clause(query.as_ref(), documents, &embedding) {
            Some(Clause::Head(index)) => heads.push(index),
            Some(Clause::Cluster(indices)) => cluster = Some(indices),
            None => (),
        }
    }
    let cluster =
        cluster.filter(|indices| matches!(heads.as_slice(), [head] if !indices.contains(head)));
    (heads, cluster)
}

#[cfg(test)]
#[test]
fn memory_local_clause_pair_requires_two_substantive_distinct_parts() {
    assert!(query_pair("楼上的闸门怎么开；where was the crew's spare key?").is_some());
    let [first, second] =
        query_pair("  楼上的闸门怎么开？ Also, where was the crew's spare key?  ").unwrap();
    assert!(first.ends_with("Query: 楼上的闸门怎么开？"));
    assert!(second.ends_with("Query: Also, where was the crew's spare key?"));
    for query in [
        "just one question?",
        "first;second;third",
        "inspect the cabin; ok",
        "a; b",
        "same question; SAME QUESTION",
        "same question? SAME QUESTION？",
        "Where is the hatch? Then proceed upstairs.",
        "Where is the hatch?? How do we open it?",
        "Where is the hatch? How do we open it? Should I go first?",
        "How do we open it? Why?",
    ] {
        assert!(query_pair(query).is_none());
    }
}
