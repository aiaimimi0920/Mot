//! A transient evidence graph. Nodes are observed entities, edges point to
//! records in the current authorized pool; no assertions are inferred or persisted.
use super::memory_entity_rank::{self, Name};
use crate::fx::{FxHashMap, FxHashSet};
use crate::provider::memory_observation::{
    observation_borrowed, seen_entity_identity, seen_get, seen_get_mut, SeenVal,
};
use crate::provider::store::MEMORY_HISTORY_LIMIT;

pub(super) struct Evidence {
    timeline: String,
    nodes: Vec<String>,
    fingerprint: String,
    labels: Vec<String>,
    exact_seen_with_labels: Option<String>,
    names: Vec<Name>,
}

impl Evidence {
    pub(super) fn parse(text: &str) -> Option<Self> {
        let (timeline, mut seen) = observation_borrowed(text)?;
        let (nodes, names) = entities(&seen);
        let mut exact_buf = Vec::with_capacity(text.len());
        serde_json::to_writer(&mut exact_buf, &seen).expect("serializable seen");
        let exact_seen = String::from_utf8(exact_buf).expect("valid UTF-8 seen");
        let mut labels = Vec::new();
        if !nodes.is_empty() && has_entity_label(&seen) {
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
        Some(Self {
            timeline: timeline.map_or_else(String::new, |t| t.into_owned()),
            nodes,
            fingerprint,
            labels,
            exact_seen_with_labels,
            names,
        })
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

fn has_entity_label(value: &SeenVal<'_>) -> bool {
    match value {
        SeenVal::Arr(values) => values.iter().any(has_entity_label),
        SeenVal::Obj(values) => {
            (seen_get(values, "label").is_some_and(SeenVal::is_string)
                && values
                    .iter()
                    .any(|(key, val)| seen_entity_identity(key.as_ref(), val)))
                || values.iter().any(|(_, val)| has_entity_label(val))
        }
        _ => false,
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
            if values
                .iter()
                .any(|(key, val)| seen_entity_identity(key.as_ref(), val))
            {
                if let Some(value @ SeenVal::Str(_)) = seen_get_mut(values, "label") {
                    let label = value.as_str().unwrap();
                    let trimmed = label.trim().trim_end_matches(['！', '!', '。']).trim();
                    labels.push(trimmed.split_whitespace().collect::<Vec<_>>().join(" "));
                    *value = SeenVal::Null;
                }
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

fn entities(seen: &SeenVal<'_>) -> (Vec<String>, Vec<Name>) {
    fn walk<'a>(
        value: &'a SeenVal<'a>,
        path: &mut Vec<&'a str>,
        remaining: &mut usize,
        out: &mut Vec<String>,
        names: &mut Vec<Name>,
    ) {
        if *remaining == 0 || path.len() > 6 || out.len() == 12 {
            return;
        }
        *remaining -= 1;
        match value {
            SeenVal::Obj(fields) => {
                memory_entity_rank::collect_seen(fields, path, names);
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
    let mut names = Vec::new();
    walk(seen, &mut Vec::new(), &mut 96, &mut out, &mut names);
    (out, names)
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
    if seeds.is_empty() {
        return Vec::new();
    }
    let mut graph =
        FxHashMap::<(&str, &str), Vec<usize>>::with_capacity_and_hasher(64, Default::default());
    for (index, entry) in evidence.iter().enumerate().rev() {
        if let Some(entry) = entry {
            for node in &entry.nodes {
                graph
                    .entry((&entry.timeline, node))
                    .or_default()
                    .push(index);
            }
        }
    }
    let mut visited = [false; MEMORY_HISTORY_LIMIT];
    for &s in seeds {
        if s < MEMORY_HISTORY_LIMIT {
            visited[s] = true;
        }
    }
    let mut results = Vec::new();
    for &index in seeds.iter().take(8) {
        if let Some(entry) = &evidence[index] {
            for node in &entry.nodes {
                if let Some(neighbors) = graph.get(&(entry.timeline.as_str(), node.as_str())) {
                    let mut added = 0;
                    for neighbor in neighbors.iter().copied() {
                        if neighbor < MEMORY_HISTORY_LIMIT && !visited[neighbor] {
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
