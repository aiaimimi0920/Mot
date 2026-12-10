use super::{
    bounded, cosine_ranking, post_json_bytes, MemoryRemote, RemoteRecall, VectorMatches,
    VECTOR_INPUT_LIMIT,
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    net::SocketAddrV4,
    sync::Arc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const BATCH: usize = 12;
const RERANK_RESERVE: Duration = Duration::from_millis(450);
const PRELOAD_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_CLAUSE_TIME: Duration = Duration::from_millis(160);
const MIN_CLAUSE_TIME: Duration = Duration::from_millis(55);

#[path = "memory_local_compound.rs"]
mod compound;
#[path = "memory_local_decode.rs"]
mod decode;
#[path = "memory_local_schedule.rs"]
mod schedule;
pub(in crate::provider) use compound::query_pair;
#[cfg(test)]
pub(in crate::provider) use compound::{
    clause_matches, confident_head as clause_head, MIN_CLAUSE_DOCUMENTS,
};
#[cfg(test)]
pub(in crate::provider) use schedule::frontier_probe;
pub(in crate::provider) use schedule::prioritize_cold_batches;
pub(in crate::provider) const PARTIAL_TOP_K: usize = 8;
pub(in crate::provider) const QUERY_INSTRUCTION: &str =
    "Instruct: Given a player's question, retrieve earlier in-game observations that answer it.\nQuery: ";

pub(in crate::provider) const fn partial_top_k(covered: usize) -> usize {
    // Keep the conservative width for early partial results. A larger sample
    // can expose deeper matches without encoding one more document.
    if covered >= VECTOR_INPUT_LIMIT / 2 {
        16
    } else {
        PARTIAL_TOP_K
    }
}

#[derive(Clone)]
pub(super) struct Config {
    endpoint: String,
    model: String,
    #[cfg(test)]
    pub(super) fixed_batches: bool,
    #[cfg(test)]
    pub(super) legacy_value_decode: bool,
    #[cfg(test)]
    pub(super) skip_frontier_probe: bool,
}

impl Config {
    pub(super) fn new(address: &str, model: &str) -> Result<Option<Self>, String> {
        if address.is_empty() && model.is_empty() {
            return Ok(None);
        }
        let address: SocketAddrV4 = address
            .parse()
            .map_err(|_| "memory_local_requires_ipv4_loopback")?;
        if !address.ip().is_loopback() || address.port() == 0 {
            return Err("memory_local_requires_ipv4_loopback".into());
        }
        if model.is_empty() || model.len() > 128 || model.chars().any(char::is_whitespace) {
            return Err("invalid_memory_local_model".into());
        }
        Ok(Some(Self {
            endpoint: format!("http://{address}/api/embed"),
            model: model.to_owned(),
            #[cfg(test)]
            fixed_batches: false,
            #[cfg(test)]
            legacy_value_decode: false,
            #[cfg(test)]
            skip_frontier_probe: false,
        }))
    }

    fn body(&self, input: &[&str]) -> Value {
        json!({"model":self.model, "input":input, "truncate":false, "keep_alive":"5m"})
    }

    fn timed_batches(&self) -> bool {
        #[cfg(test)]
        if self.fixed_batches {
            return false;
        }
        true
    }

    fn frontier_allowed(&self) -> bool {
        #[cfg(test)]
        if self.skip_frontier_probe {
            return false;
        }
        true
    }
}

impl MemoryRemote {
    pub(in crate::provider) fn preload_local_model(&self) -> Option<JoinHandle<bool>> {
        let cfg = self.config.local.clone()?;
        let agent = self.agent.clone();
        // This is intentionally outside the recall permit and cache: cold model
        // loading must neither consume a player's deadline nor see their data.
        match thread::Builder::new()
            .name("mot-memory-preload".into())
            .spawn(move || {
                let ready = post_json_bytes(
                    &agent,
                    &cfg.endpoint,
                    "",
                    cfg.body(&["Mot memory embedding warm-up"]),
                    PRELOAD_TIMEOUT,
                )
                .and_then(|data| decode::typed_rows(&data, 1))
                .is_some();
                if ready {
                    eprintln!("[mot-providerd] memory_local_model_preloaded");
                } else {
                    eprintln!("[mot-providerd] memory_local_model_preload_unavailable");
                }
                ready
            }) {
            Ok(worker) => Some(worker),
            Err(_) => {
                eprintln!("[mot-providerd] memory_local_model_preload_worker_unavailable");
                None
            }
        }
    }
}

type Vector = Arc<[f64]>;

/// One namespace, at most the current authorized input pool, never persisted.
#[derive(Default)]
pub(super) struct Cache {
    scope: String,
    generation: u64,
    vectors: HashMap<String, Vector>,
}

impl Cache {
    pub(super) fn for_scope(&mut self, scope: &str) -> u64 {
        if self.scope != scope {
            self.clear();
            self.scope = scope.to_owned();
        }
        self.generation
    }

    pub(super) fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.scope.clear();
        self.vectors.clear();
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.vectors.len()
    }
}

pub(in crate::provider) fn document(record: &str) -> String {
    // Revision is bookkeeping, not a semantic part of a passive sighting.
    // Keep every other field (including timeline) as part of the cache key.
    if let Ok(Value::Object(mut object)) = serde_json::from_str(record) {
        if object.get("seen").is_some_and(Value::is_object)
            && object.get("rev").and_then(Value::as_u64).is_some()
        {
            object.remove("rev");
            return bounded(&Value::Object(object).to_string());
        }
    }
    bounded(record)
}

pub(in crate::provider) fn age_stratified(documents: &[String]) -> impl Iterator<Item = &str> {
    let bounds: [usize; 5] = std::array::from_fn(|i| i * documents.len() / 4);
    // Sample all four chronological quarters in the first batch. Take the
    // newest material from the recent quarters first and the oldest from
    // the earlier quarters. Every document remains eligible on later turns.
    (0..documents.len().div_ceil(4)).flat_map(move |offset| {
        [(3, true), (0, false), (2, true), (1, false)]
            .into_iter()
            .filter_map(move |(quarter, from_end)| {
                let (lo, hi) = (bounds[quarter], bounds[quarter + 1]);
                (offset < hi - lo).then(|| {
                    let index = if from_end {
                        hi - offset - 1
                    } else {
                        lo + offset
                    };
                    documents[index].as_str()
                })
            })
    })
}

pub(in crate::provider) fn numeric_pattern(text: &str) -> String {
    let mut previous_digit = false;
    text.chars()
        .filter_map(|ch| {
            let digit = ch.is_ascii_digit();
            let normalized = if digit {
                (!previous_digit).then_some('0')
            } else {
                Some(ch)
            };
            previous_digit = digit;
            normalized
        })
        .collect()
}

pub(in crate::provider) fn diverse_first<'a>(
    chronological_sample: impl IntoIterator<Item = &'a str>,
) -> impl Iterator<Item = &'a str> {
    let mut patterns = HashSet::new();
    let (fresh, repeats): (Vec<_>, Vec<_>) = chronological_sample
        .into_iter()
        .enumerate()
        .partition(|(_, text)| patterns.insert(numeric_pattern(text)));
    let mut fresh = fresh.into_iter().peekable();
    let mut repeats = repeats.into_iter().peekable();
    // Diversify the documents that get encoded first, not what is recalled.
    // Never move a repeated template ahead of a representative already
    // earlier in the age order. Still admit variants along the way.
    let mut issued = 0;
    std::iter::from_fn(move || {
        let next = match (fresh.peek(), repeats.peek()) {
            (Some((a, _)), Some((b, _))) if a > b && issued % 4 == 3 => repeats.next(),
            (Some(_), _) => fresh.next(),
            _ => repeats.next(),
        };
        issued += 1;
        next.map(|(_, text)| text)
    })
}

impl RemoteRecall<'_> {
    fn local_embeddings(
        &self,
        cfg: &Config,
        input: &[&str],
        deadline: Instant,
    ) -> Option<Vec<Vector>> {
        let data = self.post_to_bytes(&cfg.endpoint, "", cfg.body(input), deadline)?;
        #[cfg(test)]
        if cfg.legacy_value_decode {
            return decode::legacy_rows(&data, input.len());
        }
        decode::typed_rows(&data, input.len())
    }

    fn fill_local_batch(
        &self,
        cfg: &Config,
        batch: &[&str],
        dim: usize,
        generation: u64,
        deadline: Instant,
    ) -> Option<()> {
        if self.remote.local_cache.lock().ok()?.generation != generation {
            return None;
        }
        let vectors = self.local_embeddings(cfg, batch, deadline)?;
        if !(self.live)() {
            return None;
        }
        let mut cache = self.remote.local_cache.lock().ok()?;
        if cache.generation != generation || vectors.iter().any(|row| row.len() != dim) {
            return None;
        }
        // An unsuccessful later batch does not discard completed work.
        cache
            .vectors
            .extend(batch.iter().copied().map(str::to_owned).zip(vectors));
        Some(())
    }

    pub(super) fn local_rank(
        &self,
        cfg: &Config,
        query: &str,
        records: &[String],
    ) -> Option<VectorMatches> {
        let generation = self.cache_generation?;
        let documents: Vec<_> = records.iter().map(|record| document(record)).collect();
        let authorized: HashSet<_> = documents.iter().map(String::as_str).collect();
        let (missing, cold) = {
            let mut cache = self.remote.local_cache.lock().ok()?;
            if cache.generation != generation {
                return None;
            }
            cache
                .vectors
                .retain(|key, _| authorized.contains(key.as_str()));
            let mut keys = HashSet::new();
            let mut missing: Vec<_> = diverse_first(
                age_stratified(&documents)
                    .filter(|&text| keys.insert(text) && !cache.vectors.contains_key(text)),
            )
            .take(VECTOR_INPUT_LIMIT)
            .collect();
            let cold = cache.vectors.is_empty() && self.remote.config.rerank_model.is_empty();
            if cold {
                prioritize_cold_batches(&mut missing);
            }
            (missing, cold)
        };
        let query = bounded(query);
        let primary_input = format!("{QUERY_INSTRUCTION}{query}");
        let query_vector = self
            .local_embeddings(cfg, &[&primary_input], self.deadline)?
            .pop()?;
        let dim = query_vector.len();
        {
            let mut cache = self.remote.local_cache.lock().ok()?;
            if cache.generation != generation {
                return None;
            }
            if cache.vectors.values().any(|vector| vector.len() != dim) {
                cache.vectors.clear();
                return None;
            }
        }
        let document_deadline = if self.remote.config.rerank_model.is_empty() {
            self.deadline
        } else {
            self.deadline.checked_sub(RERANK_RESERVE)?
        };
        let timed = cold && missing.len() == VECTOR_INPUT_LIMIT && cfg.timed_batches();
        let mut full_time = Duration::ZERO;
        let mut pending = missing.as_slice();
        let mut probe = Vec::new();
        while !pending.is_empty() {
            let started = Instant::now();
            let left = document_deadline.saturating_duration_since(started);
            if left.is_zero() {
                break;
            }
            let completed = missing.len() - pending.len();
            if timed
                && cfg.frontier_allowed()
                && completed == schedule::FRONTIER_PREFIX
                && schedule::frontier_has_time(left, full_time)
                && compound::query_pair(&query).is_none()
            {
                probe = schedule::frontier_probe(&missing);
                if !probe.is_empty() {
                    // This is the last chance at a new signal under the same deadline.
                    // Preserve the contiguous ranks even if the request times out.
                    let _ = self.fill_local_batch(cfg, &probe, dim, generation, document_deadline);
                    break;
                }
            }
            // Earlier partial rank sets still have more churn. Change only
            // the tail of a full cold queue, after seven batches have landed.
            let size = if timed && completed >= VECTOR_INPUT_LIMIT - BATCH {
                schedule::timed_batch_size(pending.len(), left, full_time)
            } else {
                pending.len().min(BATCH)
            };
            let (batch, rest) = pending.split_at(size);
            if self
                .fill_local_batch(cfg, batch, dim, generation, document_deadline)
                .is_none()
            {
                break;
            }
            if timed && size == BATCH {
                let elapsed = started.elapsed();
                full_time = if full_time.is_zero() {
                    elapsed
                } else {
                    (full_time + elapsed) / 2
                };
            }
            pending = rest;
        }
        if !(self.live)() {
            return None;
        }
        let cache = self.remote.local_cache.lock().ok()?;
        if cache.generation != generation || cache.vectors.is_empty() {
            return None;
        }
        let embedding = |key: &str| cache.vectors.get(key).map(|row| row.as_ref());
        let mut rank = rank_unique(&query_vector, &documents, |key| {
            (!probe.contains(&key)).then(|| embedding(key)).flatten()
        })?;
        if cache.vectors.len() != authorized.len() {
            // Partial coverage can produce useful hits, but should not occupy
            // the entire rank budget ahead of lexical and graph evidence.
            rank.truncate(partial_top_k(cache.vectors.len()));
        }
        let mut matches = VectorMatches::from(rank);
        if !probe.is_empty() {
            matches.scouted_head = compound::confident_head(&query_vector, &documents, embedding)
                .filter(|&i| probe.contains(&documents[i].as_str()));
        }
        let now = Instant::now();
        let pair = (!matches.primary.is_empty()
            && self.remote.config.rerank_model.is_empty()
            && cache.vectors.len() >= compound::MIN_CLAUSE_DOCUMENTS
            && self.deadline.saturating_duration_since(now) >= MIN_CLAUSE_TIME)
            .then(|| compound::query_pair(&query))
            .flatten();
        drop(cache);
        if let Some(pair) = pair {
            let deadline = self.deadline.min(now + MAX_CLAUSE_TIME);
            let input = pair.each_ref().map(String::as_str);
            let clauses = self.local_embeddings(cfg, &input, deadline);
            let cache = self.remote.local_cache.lock().ok()?;
            if !(self.live)() || cache.generation != generation {
                return None;
            }
            if let Some(clauses) = clauses.filter(|rows| rows.iter().all(|row| row.len() == dim)) {
                (matches.clauses, matches.clause_cluster) =
                    compound::clause_matches(&clauses, &documents, |key| {
                        cache.vectors.get(key).map(|row| row.as_ref())
                    });
            }
        }
        Some(matches)
    }
}

pub(in crate::provider) fn rank_unique<'a>(
    query: &[f64],
    documents: &[String],
    vector: impl Fn(&str) -> Option<&'a [f64]>,
) -> Option<Vec<usize>> {
    // Let each distinct embedded document cast one vote (using its latest
    // observation). Preserve the chronological tie break of cosine_ranking.
    let mut seen = HashSet::new();
    let mut ranked_inputs: Vec<_> = (0..documents.len())
        .rev()
        .filter(|&i| seen.insert(documents[i].as_str()))
        .filter_map(|i| vector(&documents[i]).map(|row| (i, row)))
        .collect();
    ranked_inputs.reverse();
    let (indices, rows): (Vec<_>, Vec<_>) = ranked_inputs.into_iter().unzip();
    Some(
        cosine_ranking(query, &rows)?
            .into_iter()
            .map(|i| indices[i])
            .collect(),
    )
}

#[cfg(test)]
#[test]
fn memory_local_age_strata_cover_each_history_size_without_duplicates() {
    let docs: Vec<_> = (0..super::MEMORY_HISTORY_LIMIT)
        .map(|i| i.to_string())
        .collect();
    for len in 0..=docs.len() {
        let mut order: Vec<_> = age_stratified(&docs[..len])
            .map(|s| s.parse::<usize>().unwrap())
            .collect();
        order.sort_unstable();
        assert_eq!(order, (0..len).collect::<Vec<_>>(), "history size {len}");
    }

    let quarter = docs.len() / 4;
    let mut counts = [0; 4];
    for doc in age_stratified(&docs).take(BATCH) {
        counts[doc.parse::<usize>().unwrap() / quarter] += 1;
    }
    assert_eq!(counts, [3, 3, 3, 3]);
}

#[cfg(test)]
#[test]
fn memory_local_first_batch_diversifies_templates_without_changing_text() {
    let mut docs: Vec<_> = (0..120).map(|i| format!("forecast sample {i}")).collect();
    for (i, clue) in [(7, "blue key"), (44, "amber battery"), (67, "violet door")] {
        docs[i] = clue.into();
    }
    let age = age_stratified(&docs).collect::<Vec<_>>();
    let scheduled = diverse_first(age.iter().copied()).collect::<Vec<_>>();
    assert!(!age[..BATCH].contains(&"blue key"));
    for clue in ["blue key", "amber battery", "violet door"] {
        assert!(scheduled[..BATCH].contains(&clue));
    }
    assert_eq!(
        scheduled.iter().copied().collect::<HashSet<_>>(),
        age.iter().copied().collect::<HashSet<_>>()
    );
    assert_eq!(scheduled.len(), docs.len());
    assert_eq!(
        &scheduled[..4],
        &[age[0], "blue key", "amber battery", age[1]]
    );
    // A repeat may keep an early slot but cannot take one from a unique
    // observation that was already ahead of it in the age order.
    let input = ["bell 1", "copper", "silver", "gold", "bell 2", "bell 3"];
    assert_eq!(diverse_first(input).collect::<Vec<_>>(), input);
}
