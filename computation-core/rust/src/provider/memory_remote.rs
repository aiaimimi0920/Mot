//! Opt-in retrieval; never shares planning credentials or follows redirects.
use super::store::MEMORY_HISTORY_LIMIT;
use serde_json::{json, Value};
use std::{
    io::Read,
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

#[path = "memory_local.rs"]
mod local;
#[cfg(test)]
pub(in crate::provider) use local::{
    age_stratified, clause_head, clause_matches, diverse_first, document as local_document,
    frontier_probe, partial_top_k, prioritize_cold_batches, rank_unique, MIN_CLAUSE_DOCUMENTS,
    PARTIAL_TOP_K, QUERY_INSTRUCTION,
};
pub(in crate::provider) use local::{numeric_pattern, query_pair};

const DEADLINE: Duration = Duration::from_millis(1600);
const MAX_RESPONSE: u64 = 4 * 1024 * 1024;
const MAX_VECTOR_DIMENSION: usize = 2048;
const RERANK_LIMIT: usize = 32;
pub(super) const VECTOR_INPUT_LIMIT: usize = 96;

#[derive(Default)]
pub struct MemorySearchConfig {
    origin: String,
    key: String,
    embedding_model: String,
    rerank_model: String,
    local: Option<local::Config>,
}

impl MemorySearchConfig {
    pub fn cohere(
        origin: &str,
        key: String,
        embedding_model: &str,
        rerank_model: &str,
    ) -> Result<Self, String> {
        let embedding_model = embedding_model.trim();
        let rerank_model = rerank_model.trim();
        if embedding_model.is_empty() && rerank_model.is_empty() {
            return Ok(Self::default());
        }
        let origin = origin.trim().trim_end_matches('/');
        let (scheme, authority) = origin
            .split_once("://")
            .ok_or("memory_api_requires_origin")?;
        let (host, port) = authority
            .split_once(':')
            .map_or((authority, None), |(host, port)| (host, Some(port)));
        let lower_host = host.to_ascii_lowercase();
        let is_loopback = matches!(lower_host.as_str(), "127.0.0.1" | "localhost");
        if !valid_memory_host(&lower_host, is_loopback)
            || port.is_some_and(|p| !p.parse::<u16>().is_ok_and(|p| p > 0))
            || !(scheme == "https" || (scheme == "http" && is_loopback))
            || (!is_loopback && key.trim().is_empty())
            || key.trim().bytes().any(|c| c.is_ascii_control())
        {
            return Err("invalid_memory_api_origin_or_key".into());
        }
        Ok(Self {
            origin: origin.into(),
            key: key.trim().into(),
            embedding_model: embedding_model.into(),
            rerank_model: rerank_model.into(),
            local: None,
        })
    }

    pub fn with_local_embedding(mut self, address: &str, model: &str) -> Result<Self, String> {
        self.local = local::Config::new(address.trim(), model.trim())?;
        if self.local.is_some() && !self.embedding_model.is_empty() {
            return Err("memory_embedding_backends_conflict".into());
        }
        Ok(self)
    }

    #[cfg(test)]
    pub(super) fn with_fixed_local_batches(mut self) -> Self {
        self.local
            .as_mut()
            .expect("local model configured")
            .fixed_batches = true;
        self
    }

    #[cfg(test)]
    pub(super) fn with_legacy_local_decode(mut self) -> Self {
        self.local
            .as_mut()
            .expect("local model configured")
            .legacy_value_decode = true;
        self
    }

    #[cfg(test)]
    pub(super) fn without_frontier_probe(mut self) -> Self {
        self.local
            .as_mut()
            .expect("local model configured")
            .skip_frontier_probe = true;
        self
    }
}

pub(super) struct MemoryRemote {
    config: MemorySearchConfig,
    agent: ureq::Agent,
    permit: Mutex<()>,
    local_cache: Mutex<local::Cache>,
}

pub(super) struct RemoteRecall<'a> {
    remote: &'a MemoryRemote,
    _permit: MutexGuard<'a, ()>,
    deadline: Instant,
    live: &'a dyn Fn() -> bool,
    cache_generation: Option<u64>,
}

#[derive(Default)]
pub(super) struct VectorMatches {
    pub(super) primary: Vec<usize>,
    pub(super) clauses: Vec<usize>,
    /// Two already-present leaders required before admitting the third index.
    pub(super) clause_cluster: Option<[usize; 3]>,
    /// Single late-budget candidate; never fed back into fusion.
    pub(super) scouted_head: Option<usize>,
}

impl From<Vec<usize>> for VectorMatches {
    fn from(primary: Vec<usize>) -> Self {
        Self {
            primary,
            ..Self::default()
        }
    }
}

impl MemoryRemote {
    pub(super) fn new(config: MemorySearchConfig) -> Self {
        Self {
            config,
            agent: ureq::AgentBuilder::new()
                .redirects(0)
                .try_proxy_from_env(false)
                .build(),
            permit: Mutex::new(()),
            local_cache: Mutex::default(),
        }
    }

    pub(super) fn start<'a>(
        &'a self,
        namespace: &str,
        live: &'a dyn Fn() -> bool,
    ) -> Option<RemoteRecall<'a>> {
        if (self.config.origin.is_empty() && self.config.local.is_none()) || !live() {
            return None;
        }
        let permit = self.permit.try_lock().ok()?;
        Some(RemoteRecall {
            remote: self,
            _permit: permit,
            deadline: Instant::now() + DEADLINE,
            live,
            cache_generation: self
                .config
                .local
                .as_ref()
                .map(|_| self.local_cache.lock().unwrap().for_scope(namespace)),
        })
    }

    pub(super) fn clear_local_cache(&self) {
        if self.config.local.is_some() {
            self.local_cache.lock().unwrap().clear();
        }
    }

    #[cfg(test)]
    pub(super) fn local_cache_documents(&self) -> usize {
        self.local_cache.lock().unwrap().len()
    }
}

impl RemoteRecall<'_> {
    fn post(&self, operation: &str, body: Value) -> Option<Value> {
        let cfg = &self.remote.config;
        let bytes = self.post_to_bytes(
            &format!("{}/v2/{operation}", cfg.origin),
            &cfg.key,
            body,
            self.deadline,
        )?;
        serde_json::from_slice(&bytes).ok()
    }

    fn post_to_bytes(
        &self,
        url: &str,
        key: &str,
        body: Value,
        deadline: Instant,
    ) -> Option<Vec<u8>> {
        if !(self.live)() {
            return None;
        }
        let timeout = deadline.checked_duration_since(Instant::now())?;
        post_json_bytes(&self.remote.agent, url, key, body, timeout)
    }

    fn embeddings(&self, texts: &[String], input_type: &str) -> Option<Vec<Vec<f64>>> {
        let data = self.post(
            "embed",
            json!({
                "model": self.remote.config.embedding_model,
                "input_type": input_type, "texts": texts, "embedding_types": ["float"],
            }),
        )?;
        let rows = data["embeddings"]["float"].as_array()?;
        if rows.len() != texts.len() {
            return None;
        }
        rows.iter().map(unit_vector).collect()
    }

    #[cfg(test)]
    pub(super) fn vector_rank(&self, query: &str, records: &[String]) -> Vec<usize> {
        self.vector_matches(query, records).primary
    }

    pub(super) fn vector_matches(&self, query: &str, records: &[String]) -> VectorMatches {
        if (self.remote.config.embedding_model.is_empty() && self.remote.config.local.is_none())
            || records.is_empty()
            || records.len() > MEMORY_HISTORY_LIMIT
        {
            return VectorMatches::default();
        }
        self.try_vector_rank(query, records).unwrap_or_else(|| {
            eprintln!("[mot-providerd] memory_search_embedding_unavailable");
            VectorMatches::default()
        })
    }

    fn try_vector_rank(&self, query: &str, records: &[String]) -> Option<VectorMatches> {
        if let Some(config) = &self.remote.config.local {
            return self.local_rank(config, query, records);
        }
        // The larger history is only encoded on the opted-in loopback path.
        // A paid/external embedder still sees at most the recent 96 documents.
        let start = records.len().saturating_sub(VECTOR_INPUT_LIMIT);
        let mut queries = self.embeddings(&[bounded(query)], "search_query")?;
        let query = queries.pop()?;
        let documents: Vec<_> = records[start..]
            .iter()
            .map(|record| bounded(record))
            .collect();
        let vectors = self.embeddings(&documents, "search_document")?;
        Some(
            cosine_ranking(&query, &vectors)?
                .into_iter()
                .map(|i| i + start)
                .collect::<Vec<_>>()
                .into(),
        )
    }

    pub(super) fn rerank(&self, query: &str, records: &[String], ranking: &mut [usize]) -> usize {
        let n = ranking.len().min(RERANK_LIMIT);
        if self.remote.config.rerank_model.is_empty() || n < 2 {
            return 0;
        }
        let docs: Vec<_> = ranking[..n]
            .iter()
            .map(|&index| bounded(&records[index]))
            .collect();
        let result = self
            .post(
                "rerank",
                json!({
                    "model": self.remote.config.rerank_model, "query": bounded(query),
                    "documents": docs, "top_n": n,
                }),
            )
            .and_then(|value| rerank_indices(&value, &ranking[..n]));
        if let Some(indices) = result {
            ranking[..n].copy_from_slice(&indices);
            n
        } else {
            eprintln!("[mot-providerd] memory_search_rerank_unavailable");
            0
        }
    }
}

fn post_json_bytes(
    agent: &ureq::Agent,
    url: &str,
    key: &str,
    body: Value,
    timeout: Duration,
) -> Option<Vec<u8>> {
    if timeout.is_zero() {
        return None;
    }
    let mut request = agent
        .post(url)
        .set("Content-Type", "application/json")
        .timeout(timeout);
    if !key.is_empty() {
        request = request.set("Authorization", &format!("Bearer {key}"));
    }
    let response = request.send_string(&body.to_string()).ok()?;
    if response.status() != 200 {
        return None;
    }
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_RESPONSE + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_RESPONSE {
        return None;
    }
    Some(bytes)
}

fn bounded(text: &str) -> String {
    text.chars().take(512).collect()
}

fn valid_memory_host(lower_host: &str, is_loopback: bool) -> bool {
    if lower_host.is_empty()
        || lower_host.starts_with(['.', '-'])
        || lower_host.ends_with(['.', '-'])
        || lower_host.contains("..")
        || !lower_host
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'-'))
    {
        return false;
    }
    if is_loopback {
        return true;
    }
    if !lower_host.contains('.')
        || matches!(
            lower_host,
            "metadata.google.internal" | "metadata.goog" | "metadata" | "instance-data"
        )
        || [
            ".localhost",
            ".local",
            ".internal",
            ".home.arpa",
            ".lan",
            ".intranet",
            ".corp",
            ".private",
            ".svc",
        ]
        .iter()
        .any(|suffix| lower_host.ends_with(suffix))
    {
        return false;
    }
    let last_label = lower_host.rsplit('.').next().unwrap_or("");
    if last_label.bytes().all(|b| b.is_ascii_digit()) {
        // Any host with an all-numeric final label must be a canonical 4-octet
        // public IPv4 literal (rejects `2130706433`, `127.1`, octal `0177.0.0.1`,
        // RFC1918, link-local IMDS `169.254.169.254`, and CGNAT `100.64.0.0/10`).
        let mut octets = [0u8; 4];
        let mut parts = lower_host.split('.');
        for slot in &mut octets {
            let Some(part) = parts.next() else {
                return false;
            };
            if part.is_empty() || (part.len() > 1 && part.starts_with('0')) {
                return false;
            }
            let Ok(val) = part.parse::<u8>() else {
                return false;
            };
            *slot = val;
        }
        if parts.next().is_some() {
            return false;
        }
        let [a, b, _, _] = octets;
        if a == 0
            || a == 10
            || a == 127
            || (a == 100 && (64..=127).contains(&b))
            || (a == 169 && b == 254)
            || (a == 172 && (16..=31).contains(&b))
            || (a == 192 && (b == 0 || b == 168))
            || (a == 198 && (b == 18 || b == 19))
            || a >= 224
        {
            return false;
        }
    }
    true
}

pub(in crate::provider) fn unit_vector(value: &Value) -> Option<Vec<f64>> {
    let row = value.as_array()?;
    if row.len() > MAX_VECTOR_DIMENSION {
        return None;
    }
    normalize_vector(row.iter().map(Value::as_f64).collect::<Option<Vec<_>>>()?)
}

fn normalize_vector(mut numbers: Vec<f64>) -> Option<Vec<f64>> {
    let length = numbers.iter().map(|v| v * v).sum::<f64>().sqrt();
    if !length.is_finite() || length <= 0.0 {
        return None;
    }
    for number in &mut numbers {
        *number /= length;
    }
    Some(numbers)
}

pub(in crate::provider) fn cosine_ranking(
    query: &[f64],
    vectors: &[impl AsRef<[f64]>],
) -> Option<Vec<usize>> {
    if vectors.iter().any(|row| row.as_ref().len() != query.len()) {
        return None;
    }
    let mut ranked: Vec<_> = vectors
        .iter()
        .enumerate()
        .filter_map(|(index, row)| {
            let score = row
                .as_ref()
                .iter()
                .zip(query)
                .map(|(a, b)| a * b)
                .sum::<f64>();
            (score > 0.0).then_some((index, score))
        })
        .collect();
    ranked.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
    Some(
        ranked
            .into_iter()
            .take(24)
            .map(|(index, _)| index)
            .collect(),
    )
}

fn rerank_indices(response: &Value, ranking: &[usize]) -> Option<Vec<usize>> {
    let rows = response["results"].as_array()?;
    if rows.len() != ranking.len() {
        return None;
    }
    let mut seen = [false; RERANK_LIMIT];
    rows.iter()
        .map(|row| {
            let index = usize::try_from(row["index"].as_u64()?).ok()?;
            let mapped = *ranking.get(index)?;
            let score = row["relevance_score"].as_f64()?;
            (!std::mem::replace(&mut seen[index], true) && (0.0..=1.0).contains(&score))
                .then_some(mapped)
        })
        .collect()
}

#[cfg(test)]
#[path = "memory_remote_tests.rs"]
mod tests;
