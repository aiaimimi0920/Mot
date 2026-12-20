//! Plan A Dual-Source Text-to-Speech (TTS):
//! 1. Cloud Configurable OpenAI-Compatible TTS (`POST {base_url}/audio/speech` -> WAV).
//! 2. Local Zero-Config Persistent Warm Windows Native Speech Synthesizer (`System.Speech.Synthesis`),
//!    kept alive over pipes with UTF-8 metadata and raw RIFF/WAVE replies, with no temp files.

use crate::cloud_voice::Endpoint;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod windows_worker;
use windows_worker::WarmPowershellSynth;

const MAX_LOCAL_TEXT_BYTES: usize = 4096;
const CLOUD_AUTO_COOLDOWN: Duration = Duration::from_secs(15);
const MAX_CACHED_WAVS: usize = 48;
const MAX_CACHED_WAV_BYTES: usize = 8 * 1024 * 1024;
const MAX_SINGLE_WAV_BYTES: usize = 1_048_576;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TtsConfig {
    /// `"auto"` (Cloud if configured -> Local Warm Windows TTS), `"local"`, or `"cloud"`
    pub provider: String,
    pub enabled: bool,
    pub cloud_base_url: String,
    pub cloud_api_key: String,
    pub cloud_model: String,
    pub cloud_voice: String,
    pub speed: f32,
    /// Windows SAPI speaking rate `[-4..=6]`, default `1` (brisk natural gaming teammate pace)
    pub local_rate: i32,
    pub local_voice_hint: String,
}

impl Default for TtsConfig {
    fn default() -> Self {
        Self {
            provider: "auto".to_string(),
            enabled: true,
            cloud_base_url: String::new(),
            cloud_api_key: String::new(),
            cloud_model: "gpt-4o-mini-tts".to_string(),
            cloud_voice: "alloy".to_string(),
            speed: 1.08,
            local_rate: 1,
            local_voice_hint: "zh-CN".to_string(),
        }
    }
}

impl TtsConfig {
    pub fn cloud_is_configured(&self) -> bool {
        !self.cloud_base_url.trim().is_empty()
    }

    pub(crate) fn cloud_first(&self) -> bool {
        let mode = self.provider.trim();
        mode.eq_ignore_ascii_case("cloud")
            || (!mode.eq_ignore_ascii_case("local") && self.cloud_is_configured())
    }

    pub(crate) fn upload_changed(&self, next: &Self) -> bool {
        self.cloud_first() != next.cloud_first()
            || (self.cloud_first()
                && (self.cloud_route() != next.cloud_route()
                    || self.cloud_api_key != next.cloud_api_key))
    }

    fn cloud_route(&self) -> [&str; 3] {
        fn fallback<'a>(value: &'a str, default: &'static str) -> &'a str {
            if value.is_empty() {
                default
            } else {
                value
            }
        }
        [
            self.cloud_base_url.trim().trim_end_matches('/'),
            fallback(self.cloud_model.trim(), "gpt-4o-mini-tts"),
            fallback(self.cloud_voice.trim(), "alloy"),
        ]
    }
}

/// Persistent warm local TTS synthesizer with a bounded cache for repeated clauses.
pub struct WarmLocalTtsEngine {
    inner: Mutex<Option<WarmPowershellSynth>>,
    wav_cache: Mutex<LocalWavCache>,
    cloud_cooldown: Mutex<CloudTtsCooldown>,
}

type WavKey<'a> = (i32, &'a str, &'a str);
type WavResponse = (Vec<u8>, String);

struct WavCacheEntry {
    rate: i32,
    voice_hint: String,
    text: String,
    response: Arc<WavResponse>,
}

#[derive(Default)]
struct LocalWavCache {
    // At most 48 entries, least recently used first. Borrowed keys avoid allocations on lookup.
    entries: VecDeque<WavCacheEntry>,
    bytes: usize,
}

impl LocalWavCache {
    fn position(&self, key: WavKey<'_>) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| (entry.rate, entry.voice_hint.as_str(), entry.text.as_str()) == key)
    }

    fn get(&mut self, key: WavKey<'_>) -> Option<Arc<WavResponse>> {
        let index = self.position(key)?;
        let entry = self.entries.remove(index).expect("cache position is valid");
        let response = Arc::clone(&entry.response);
        self.entries.push_back(entry);
        Some(response)
    }

    fn insert(&mut self, key: WavKey<'_>, response: &Arc<WavResponse>) {
        let size = response.0.len();
        if size > MAX_SINGLE_WAV_BYTES {
            return;
        }
        if let Some(index) = self.position(key) {
            let previous = self.entries.remove(index).expect("cache position is valid");
            self.bytes -= previous.response.0.len();
        }
        while self.entries.len() >= MAX_CACHED_WAVS || self.bytes + size > MAX_CACHED_WAV_BYTES {
            let oldest = self.entries.pop_front().expect("cache exceeds its budget");
            self.bytes -= oldest.response.0.len();
        }
        let (rate, voice_hint, text) = key;
        self.entries.push_back(WavCacheEntry {
            rate,
            voice_hint: voice_hint.to_owned(),
            text: text.to_owned(),
            response: Arc::clone(response),
        });
        self.bytes += size;
    }
}

#[derive(Default)]
struct CloudTtsCooldown {
    generation: u64,
    entries: Vec<([String; 3], Instant)>,
}

impl CloudTtsCooldown {
    fn begin(&self, route: [&str; 3], now: Instant) -> Option<u64> {
        (!self
            .entries
            .iter()
            .any(|(key, until)| now < *until && key.each_ref().map(String::as_str) == route))
        .then_some(self.generation)
    }

    fn record_failure(&mut self, route: [&str; 3], generation: u64, now: Instant) {
        // A request sent before the config reset must not reinstate a cooldown.
        if self.generation != generation {
            return;
        }
        self.entries
            .retain(|(key, until)| now < *until && key.each_ref().map(String::as_str) != route);
        self.entries
            .push((route.map(str::to_owned), now + CLOUD_AUTO_COOLDOWN));
    }
}

impl Default for WarmLocalTtsEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl WarmLocalTtsEngine {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(None),
            wav_cache: Mutex::new(LocalWavCache::default()),
            cloud_cooldown: Mutex::new(CloudTtsCooldown::default()),
        }
    }

    pub fn reset_cloud_cooldown(&self) {
        let mut cache = self
            .cloud_cooldown
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.generation = cache.generation.wrapping_add(1);
        cache.entries.clear();
    }

    pub fn warm_up(&self) -> Result<String, String> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| "local_tts_lock_poisoned".to_string())?;
        if let Some(existing) = guard.as_mut() {
            if existing.is_running() {
                return Ok(existing.selected_voice.clone());
            }
            *guard = None;
        }
        let worker = WarmPowershellSynth::spawn()?;
        let voice_name = worker.selected_voice.clone();
        *guard = Some(worker);
        Ok(voice_name)
    }

    /// Synthesizes `text` using Plan A routing (`auto` / `cloud` / `local`), returning `(wav_bytes, engine_tag)`.
    pub fn synthesize_wav(&self, cfg: &TtsConfig, text: &str) -> Result<(Vec<u8>, String), String> {
        self.synthesize_wav_on_local_miss(cfg, text, || {})
    }

    /// Calls the hook only before uncached local synthesis, with the worker
    /// mutex held. The hook must not block on playback or re-enter synthesis.
    pub(crate) fn synthesize_wav_on_local_miss(
        &self,
        cfg: &TtsConfig,
        text: &str,
        on_local_miss: impl FnOnce(),
    ) -> Result<(Vec<u8>, String), String> {
        self.synthesize_with(cfg, text, synthesize_cloud_openai_wav, |cfg, text| {
            self.synthesize_local_windows_wav_on_miss(
                text,
                cfg.local_rate,
                &cfg.local_voice_hint,
                on_local_miss,
            )
        })
    }

    fn synthesize_with<T>(
        &self,
        cfg: &TtsConfig,
        text: &str,
        cloud: impl FnOnce(&TtsConfig, &str) -> Result<T, String>,
        local: impl FnOnce(&TtsConfig, &str) -> Result<T, String>,
    ) -> Result<T, String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err("tts_text_empty".to_string());
        }

        let mode = cfg.provider.trim();
        if mode.eq_ignore_ascii_case("cloud") {
            return cloud(cfg, trimmed);
        }
        if cfg.cloud_first() {
            let route = cfg.cloud_route();
            let generation = self
                .cloud_cooldown
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .begin(route, Instant::now());
            if let Some(generation) = generation {
                match cloud(cfg, trimmed) {
                    Ok(res) => return Ok(res),
                    Err(e) => {
                        self.cloud_cooldown
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .record_failure(route, generation, Instant::now());
                        eprintln!(
                            "[mot-voiced] cloud TTS failed ({e}), falling back to warm local TTS"
                        );
                    }
                }
            }
        }

        local(cfg, trimmed)
    }

    pub fn synthesize_local_windows_wav(
        &self,
        text: &str,
        rate: i32,
        voice_hint: &str,
    ) -> Result<(Vec<u8>, String), String> {
        self.synthesize_local_windows_wav_on_miss(text, rate, voice_hint, || {})
    }

    fn synthesize_local_windows_wav_on_miss(
        &self,
        text: &str,
        rate: i32,
        voice_hint: &str,
        on_local_miss: impl FnOnce(),
    ) -> Result<(Vec<u8>, String), String> {
        if text.len() > MAX_LOCAL_TEXT_BYTES || voice_hint.len() > MAX_LOCAL_TEXT_BYTES {
            return Err("local_tts_input_too_large".to_string());
        }
        let (text, voice_hint) = (text.trim(), voice_hint.trim());
        let key = (rate, voice_hint, text);
        if let Some(cached) = self.cached_wav(key) {
            return Ok((*cached).clone());
        }
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| "local_tts_lock_poisoned".to_string())?;
        // A concurrent request may have filled the entry while this miss waited.
        if let Some(cached) = self.cached_wav(key) {
            drop(guard);
            return Ok((*cached).clone());
        }
        on_local_miss();
        if !guard.as_mut().is_some_and(WarmPowershellSynth::is_running) {
            *guard = None;
            *guard = Some(WarmPowershellSynth::spawn()?);
        }

        let worker = guard.as_mut().expect("warm worker initialized");
        let reply = match worker.synthesize(text, rate.clamp(-6, 8), voice_hint) {
            Ok(reply) => reply,
            Err(error) => {
                *guard = None;
                return Err(error);
            }
        };
        let result = (reply?, format!("windows-tts/{}", worker.selected_voice));
        if result.0.len() > MAX_SINGLE_WAV_BYTES {
            return Ok(result);
        }
        let response = Arc::new(result);
        self.wav_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key, &response);
        drop(guard);
        Ok((*response).clone())
    }

    fn cached_wav(&self, key: WavKey<'_>) -> Option<Arc<WavResponse>> {
        self.wav_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(key)
    }
}

#[cfg(test)]
#[test]
fn local_wav_cache_keys_are_isolated_and_hits_bypass_the_worker_mutex() {
    use std::sync::mpsc;
    let engine = WarmLocalTtsEngine::new();
    let response = Arc::new((vec![1, 2, 3], "windows-tts/fixture".into()));
    {
        let mut cache = engine.wav_cache.lock().unwrap();
        cache.insert((1, "voice-a", "你好"), &response);
        assert!(cache.get((2, "voice-a", "你好")).is_none());
        assert!(cache.get((1, "voice-b", "你好")).is_none());
        assert!(cache.get((1, "voice-a", "再见")).is_none());
    }

    std::thread::scope(|scope| {
        let worker_guard = engine.inner.lock().unwrap();
        let (tx, rx) = mpsc::channel();
        let engine = &engine;
        scope.spawn(move || {
            let _ = tx.send(engine.synthesize_local_windows_wav_on_miss(
                " 你好\n",
                1,
                " voice-a ",
                || {
                    panic!("a cache hit must not prepare playback");
                },
            ));
        });
        let hit = rx.recv_timeout(Duration::from_secs(2));
        drop(worker_guard);
        assert_eq!(
            hit.expect("cache hit waited for worker").unwrap(),
            *response
        );
    });
}

#[cfg(test)]
#[test]
fn local_wav_cache_evicts_oldest_by_entry_count_and_byte_budget() {
    let mut cache = LocalWavCache::default();
    let small = Arc::new((vec![1], "small".into()));
    let labels: Vec<_> = (0..=MAX_CACHED_WAVS).map(|i| i.to_string()).collect();
    for label in &labels[..MAX_CACHED_WAVS] {
        cache.insert((0, "", label), &small);
    }
    assert!(Arc::ptr_eq(
        &cache.get((0, "", &labels[0])).unwrap(),
        &small
    ));
    cache.insert((0, "", &labels[MAX_CACHED_WAVS]), &small);
    assert!(cache.get((0, "", &labels[1])).is_none());
    assert!(cache.get((0, "", &labels[0])).is_some());
    assert_eq!(cache.entries.len(), MAX_CACHED_WAVS);
    assert_eq!(cache.bytes, MAX_CACHED_WAVS);

    let mut cache = LocalWavCache::default();
    let large = Arc::new((vec![0; MAX_SINGLE_WAV_BYTES], "large".into()));
    let byte_capacity = MAX_CACHED_WAV_BYTES / MAX_SINGLE_WAV_BYTES;
    for label in &labels[..byte_capacity] {
        cache.insert((0, "", label), &large);
    }
    assert!(cache.get((0, "", &labels[0])).is_some());
    cache.insert((0, "", &labels[byte_capacity]), &large);
    assert!(cache.get((0, "", &labels[1])).is_none());
    assert!(cache.get((0, "", &labels[0])).is_some());
    assert_eq!(cache.entries.len(), byte_capacity);
    assert_eq!(cache.bytes, MAX_CACHED_WAV_BYTES);

    let oversized = Arc::new((vec![0; MAX_SINGLE_WAV_BYTES + 1], "oversized".into()));
    cache.insert((0, "", "oversized"), &oversized);
    assert!(cache.get((0, "", "oversized")).is_none());
    assert_eq!(cache.entries.len(), byte_capacity);
    assert_eq!(cache.bytes, MAX_CACHED_WAV_BYTES);
}

#[cfg(test)]
#[test]
fn cloud_auto_cooldown_skips_down_endpoint_until_reset_and_never_blocks_explicit_cloud() {
    use std::{cell::Cell, net::TcpListener};

    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut cfg = TtsConfig {
        cloud_base_url: format!("http://127.0.0.1:{port}"),
        ..TtsConfig::default()
    };
    let engine = WarmLocalTtsEngine::new();
    let attempts = Cell::new(0);
    let cloud = |cfg: &TtsConfig, text: &str| {
        attempts.set(attempts.get() + 1);
        synthesize_cloud_openai_wav(cfg, text)
    };
    let local = |_: &TtsConfig, _: &str| Ok((vec![], "local-fixture".to_owned()));
    assert_eq!(
        engine
            .synthesize_with(&cfg, "first", cloud, local)
            .unwrap()
            .1,
        "local-fixture"
    );
    assert_eq!(
        engine
            .synthesize_with(&cfg, "second", cloud, local)
            .unwrap()
            .1,
        "local-fixture"
    );
    assert_eq!(attempts.get(), 1);

    cfg.provider = "cloud".into();
    let err = engine
        .synthesize_with(&cfg, "explicit", cloud, |_, _| {
            panic!("cloud must not fall back")
        })
        .unwrap_err();
    assert!(err.starts_with("cloud_tts_http_failed:"));
    assert_eq!(attempts.get(), 2);

    cfg.provider = "auto".into();
    cfg.cloud_voice = "other-voice".into();
    engine
        .synthesize_with(&cfg, "different route", cloud, local)
        .unwrap();
    assert_eq!(attempts.get(), 3);
    engine.reset_cloud_cooldown();
    engine
        .synthesize_with(&cfg, "after configuration update", cloud, local)
        .unwrap();
    assert_eq!(attempts.get(), 4);
}

#[cfg(test)]
#[test]
fn cloud_cooldown_expires_at_fifteen_seconds_and_ignores_stale_failures() {
    let engine = WarmLocalTtsEngine::new();
    let route = ["https://example.invalid", "model", "voice"];
    let now = Instant::now();
    let generation = {
        let mut cache = engine.cloud_cooldown.lock().unwrap();
        let generation = cache.begin(route, now).unwrap();
        cache.record_failure(route, generation, now);
        assert!(cache
            .begin(route, now + Duration::from_millis(14_999))
            .is_none());
        assert_eq!(
            cache.begin(route, now + Duration::from_secs(15)),
            Some(generation)
        );
        generation
    };
    engine.reset_cloud_cooldown();
    let mut cache = engine.cloud_cooldown.lock().unwrap();
    cache.record_failure(route, generation, now);
    assert!(cache.begin(route, now).is_some());
}

pub fn synthesize_cloud_openai_wav(
    cfg: &TtsConfig,
    text: &str,
) -> Result<(Vec<u8>, String), String> {
    let [base, model, voice] = cfg.cloud_route();
    if base.is_empty() {
        return Err("cloud_tts_base_url_empty".to_string());
    }
    let url = if base.ends_with("/audio/speech") {
        base.to_string()
    } else {
        format!("{base}/audio/speech")
    };
    let body = json!({
        "model": model,
        "input": text,
        "voice": voice,
        "response_format": "wav",
        "speed": cfg.speed.clamp(0.5, 2.5),
    });

    let wav_bytes = Endpoint::Speech.post(
        &cfg.provider,
        &url,
        &cfg.cloud_api_key,
        "application/json",
        body.to_string().as_bytes(),
    )?;
    if !matches!(
        crate::audio_io::wav_duration_and_rate(&wav_bytes),
        Ok((1.., _))
    ) {
        return Err("cloud_tts_response_not_wav".to_string());
    }
    Ok((wav_bytes, format!("cloud-openai-tts/{model}/{voice}")))
}
