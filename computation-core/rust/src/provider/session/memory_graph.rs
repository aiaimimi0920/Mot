//! A transient evidence graph. Nodes are observed entities, edges point to
//! records in the current authorized pool; no assertions are inferred or persisted.
use super::memory_entity_rank::{Name, NameQuery, RecordNames};
use crate::fx::{FxHashMap, FxHashSet};
use crate::provider::memory_observation::{
    observation_borrowed, seen_entity_identity, seen_get, seen_get_mut, SeenVal,
};
use crate::provider::store::MEMORY_HISTORY_LIMIT;
use std::borrow::Cow;

pub(super) struct Evidence {
    timeline: String,
    nodes: Vec<String>,
    fingerprint: String,
    labels: Vec<String>,
    exact_seen_with_labels: Option<String>,
    names: Vec<Name>,
}

impl Evidence {
    #[cfg(test)]
    pub(super) fn parse(text: &str) -> Option<Self> {
        Self::parse_for(text, &NameQuery::new(""))
    }

    pub(super) fn parse_for(text: &str, query: &NameQuery) -> Option<Self> {
        let (timeline, seen) = observation_borrowed(text)?;
        Some(Self::from_observation(text.len(), timeline, seen, query))
    }

    pub(super) fn from_observation(
        size: usize,
        timeline: Option<Cow<'_, str>>,
        mut seen: SeenVal<'_>,
        query: &NameQuery,
    ) -> Self {
        let (nodes, names) = entities(&seen, query);
        let mut exact_buf = Vec::with_capacity(size);
        serde_json::to_writer(&mut exact_buf, &seen).expect("serializable seen");
        let exact_seen = String::from_utf8(exact_buf).expect("valid UTF-8 seen");
        let mut labels = Vec::new();
        if !nodes.is_empty() {
            extract_labels(&mut seen, &mut labels);
        }
        let (fingerprint, exact_seen_with_labels) = if labels.is_empty() {
            (exact_seen, None)
        } else {
            let mut fp_buf = Vec::with_capacity(exact_seen.len());
            serde_json::to_writer(&mut fp_buf, &seen).expect("serializable seen");
            (
                String::from_utf8(fp_buf).expect("valid UTF-8 seen"),
                Some(exact_seen),
            )
        };
        Self {
            timeline: timeline.map_or_else(String::new, Cow::into_owned),
            nodes,
            fingerprint,
            labels,
            exact_seen_with_labels,
            names,
        }
    }

    pub(super) fn near_repeat(&self, other: &Self) -> bool {
        self.timeline == other.timeline
            && self.fingerprint == other.fingerprint
            && self.labels.len() == other.labels.len()
            && self
                .labels
                .iter()
                .zip(&other.labels)
                .all(|(a, b)| near_label(a, b))
    }

    pub(super) fn names_entity(&self) -> bool {
        !self.nodes.is_empty()
    }

    pub(super) fn same_sighting(&self, other: &Self) -> bool {
        self.ranking_key() == other.ranking_key()
    }

    pub(super) fn names(&self) -> (&str, &[Name]) {
        (&self.timeline, &self.names)
    }

    pub(super) fn ranking_key(&self) -> (&str, &str) {
        // Wording variants can match different queries; only exactly equal
        // observations in the same timeline share a rank representative.
        (
            &self.timeline,
            self.exact_seen_with_labels
                .as_deref()
                .unwrap_or(&self.fingerprint),
        )
    }
}

fn extract_labels(value: &mut SeenVal<'_>, labels: &mut Vec<String>) {
    match value {
        SeenVal::Arr(values) => {
            for value in values {
                extract_labels(value, labels);
            }
        }
        SeenVal::Obj(values) => {
            // Only explicit entity display labels get a separate comparison.
            // Everything else, including geometry and semantics, must match.
            if seen_get(values, "label").is_some_and(SeenVal::is_string)
                && values
                    .iter()
                    .any(|(key, val)| seen_entity_identity(key.as_ref(), val))
            {
                let value = seen_get_mut(values, "label").unwrap();
                let label = value.as_str().unwrap();
                let trimmed = label.trim().trim_end_matches(['！', '!', '。']).trim();
                let mut normalized = String::with_capacity(trimmed.len());
                for word in trimmed.split_whitespace() {
                    if !normalized.is_empty() {
                        normalized.push(' ');
                    }
                    normalized.push_str(word);
                }
                labels.push(normalized);
                *value = SeenVal::Null;
            }
            for (_, value) in values.iter_mut() {
                extract_labels(value, labels);
            }
        }
        _ => {}
    }
}

fn near_label(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    // Allow one insertion/deletion of display whitespace or a typographic
    // separator; never make a character substitution or combine digits.
    let mut left = short.chars().peekable();
    let mut right = long.chars().peekable();
    let mut previous = None;
    let mut edited = false;
    while let Some(c) = right.next() {
        if left.peek() == Some(&c) {
            previous = left.next();
        } else if edited
            || !(c.is_whitespace() || matches!(c, '·' | '・'))
            || (previous.is_some_and(|ch: char| ch.is_numeric())
                && right.peek().is_some_and(|ch| ch.is_numeric()))
        {
            return false;
        } else {
            edited = true;
        }
    }
    edited && left.next().is_none()
}

fn entities(seen: &SeenVal<'_>, query: &NameQuery) -> (Vec<String>, Vec<Name>) {
    fn walk<'a>(
        value: &'a SeenVal<'a>,
        path: &mut Vec<&'a str>,
        remaining: &mut usize,
        out: &mut Vec<String>,
        names: &mut RecordNames<'_>,
    ) {
        if *remaining == 0 || path.len() > 6 || out.len() == 12 {
            return;
        }
        *remaining -= 1;
        match value {
            SeenVal::Obj(fields) => {
                names.collect_seen(fields, path);
                for (key, val) in fields {
                    if *remaining == 0 || out.len() == 12 {
                        break;
                    }
                    path.push(key.as_ref());
                    if seen_entity_identity(key.as_ref(), val) {
                        out.push(
                            serde_json::to_string(&(path.as_slice(), val))
                                .expect("serializable entity node"),
                        );
                    }
                    walk(val, path, remaining, out, names);
                    path.pop();
                }
            }
            // Deltas drop unchanged array elements; identity must not use index.
            SeenVal::Arr(values) => {
                path.push("[]");
                for val in values {
                    if *remaining == 0 || out.len() == 12 {
                        break;
                    }
                    walk(val, path, remaining, out, names);
                }
                path.pop();
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    let mut names = query.record();
    walk(seen, &mut Vec::new(), &mut 96, &mut out, &mut names);
    (out, names.matches)
}

pub(super) fn ranking_representatives(evidence: &[Option<Evidence>]) -> Vec<usize> {
    let mut keys = FxHashSet::with_capacity_and_hasher(evidence.len(), Default::default());
    let mut representatives: Vec<_> = (0..evidence.len())
        .rev()
        .filter(|&i| {
            evidence[i]
                .as_ref()
                .is_none_or(|entry| keys.insert(entry.ranking_key()))
        })
        .collect();
    representatives.reverse();
    representatives
}

pub(super) fn related(evidence: &[Option<&Evidence>], seeds: &[usize]) -> Vec<usize> {
    // Fusion produces distinct seeds. Only unranked neighbors of the top
    // seeds can extend that list, so avoid building an unusable graph.
    let leaders = &seeds[..seeds.len().min(8)];
    if seeds.len() == evidence.len() {
        return Vec::new();
    }
    // Only leader nodes can be queried. Keep the full newest-first list for
    // each of them: earlier nodes may already have claimed some neighbors.
    let mut graph = FxHashMap::<(&str, &str), Vec<usize>>::default();
    for &index in leaders {
        if let Some(entry) = evidence[index] {
            for node in &entry.nodes {
                graph.entry((&entry.timeline, node)).or_default();
            }
        }
    }
    if graph.is_empty() {
        return Vec::new();
    }
    let mut visited = [false; MEMORY_HISTORY_LIMIT];
    for &s in seeds {
        if s < MEMORY_HISTORY_LIMIT {
            visited[s] = true;
        }
    }
    for (index, entry) in evidence.iter().enumerate().take(MEMORY_HISTORY_LIMIT).rev() {
        if visited[index] {
            continue;
        }
        if let Some(entry) = entry {
            for node in &entry.nodes {
                if let Some(neighbors) = graph.get_mut(&(entry.timeline.as_str(), node.as_str())) {
                    neighbors.push(index);
                }
            }
        }
    }
    let mut results = Vec::new();
    for &index in leaders {
        if let Some(entry) = &evidence[index] {
            for node in &entry.nodes {
                if let Some(neighbors) = graph.get(&(entry.timeline.as_str(), node.as_str())) {
                    let mut added = 0;
                    for neighbor in neighbors.iter().copied() {
                        if !visited[neighbor] {
                            visited[neighbor] = true;
                            results.push(neighbor);
                            added += 1;
                            if results.len() == 12 {
                                return results;
                            }
                            if added == 4 {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
    results
}

#[cfg(test)]
#[path = "memory_graph_tests.rs"]
mod tests;
