//! Plan A Dual-Source Text-to-Speech (TTS):
//! 1. Cloud Configurable OpenAI-Compatible TTS (`POST {base_url}/audio/speech` -> WAV).
//! 2. Local Zero-Config Persistent Warm Windows Native Speech Synthesizer (`System.Speech.Synthesis`),
//!    kept alive over a persistent UTF-8 stdin/stdout JSON pipe so every spoken clause synthesizes
//!    directly in memory (`MemoryStream` -> Base64 RIFF WAVE) in ~35-70ms with zero temp files or cold-start lag!

use crate::asr::cloud_voice_agent;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const WORKER_READY_TIMEOUT: Duration = Duration::from_secs(8);
const WORKER_SYNTH_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_WORKER_LINE: u64 = 24 * 1024 * 1024;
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

struct WarmPowershellSynth {
    child: Child,
    commands: mpsc::SyncSender<String>,
    replies: mpsc::Receiver<Result<Value, String>>,
    selected_voice: String,
    next_id: u64,
}

impl Drop for WarmPowershellSynth {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Persistent warm local TTS synthesizer (`~35-70ms` per utterance after one-time warm boot).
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
            if matches!(existing.child.try_wait(), Ok(None)) {
                return Ok(existing.selected_voice.clone());
            }
            *guard = None;
        }
        let worker = spawn_warm_powershell_synth()?;
        let voice_name = worker.selected_voice.clone();
        *guard = Some(worker);
        Ok(voice_name)
    }

    /// Synthesizes `text` using Plan A routing (`auto` / `cloud` / `local`), returning `(wav_bytes, engine_tag)`.
    pub fn synthesize_wav(&self, cfg: &TtsConfig, text: &str) -> Result<(Vec<u8>, String), String> {
        self.synthesize_with(cfg, text, synthesize_cloud_openai_wav, |cfg, text| {
            self.synthesize_local_windows_wav(text, cfg.local_rate, &cfg.local_voice_hint)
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
        if !mode.eq_ignore_ascii_case("local") && cfg.cloud_is_configured() {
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
        let needs_respawn = match guard.as_mut() {
            Some(w) => !matches!(w.child.try_wait(), Ok(None)),
            None => true,
        };
        if needs_respawn {
            *guard = None;
            *guard = Some(spawn_warm_powershell_synth()?);
        }

        let worker = guard.as_mut().expect("warm worker initialized");
        worker.next_id += 1;
        let req_id = worker.next_id;
        let cmd_json = json!({
            "id": req_id,
            "text": text,
            "rate": rate.clamp(-6, 8),
            "voice_hint": voice_hint,
        });
        let response = worker
            .commands
            .try_send(cmd_json.to_string())
            .map_err(|_| "local_tts_worker_unavailable".to_string())
            .and_then(|_| receive_worker_reply(&worker.replies, WORKER_SYNTH_TIMEOUT))
            .and_then(|parsed| validate_synth_reply(parsed, req_id));
        let parsed = match response {
            Ok(parsed) => parsed,
            Err(error) => {
                *guard = None;
                return Err(error);
            }
        };
        if parsed["ok"].as_bool() != Some(true) {
            let err_msg = parsed["error"].as_str().unwrap_or("unknown_tts_error");
            return Err(format!("local_tts_synth_error: {err_msg}"));
        }
        let b64 = parsed["wav_base64"]
            .as_str()
            .ok_or_else(|| "local_tts_missing_wav_base64".to_string())?;
        let wav_bytes = BASE64_STANDARD
            .decode(b64)
            .map_err(|e| format!("local_tts_base64_decode_failed: {e}"))?;
        let voice = parsed["voice"]
            .as_str()
            .unwrap_or(&worker.selected_voice)
            .to_string();
        worker.selected_voice = voice.clone();
        let result = (wav_bytes, format!("windows-tts/{voice}"));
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

fn validate_synth_reply(parsed: Value, req_id: u64) -> Result<Value, String> {
    if parsed["id"].as_u64() == Some(req_id) && parsed["ok"].is_boolean() {
        Ok(parsed)
    } else {
        Err("local_tts_reply_mismatch".to_string())
    }
}

fn receive_worker_reply(
    rx: &mpsc::Receiver<Result<Value, String>>,
    timeout: Duration,
) -> Result<Value, String> {
    rx.recv_timeout(timeout).map_err(|err| match err {
        mpsc::RecvTimeoutError::Timeout => "local_tts_worker_timeout".to_string(),
        mpsc::RecvTimeoutError::Disconnected => "local_tts_worker_disconnected".to_string(),
    })?
}

fn read_worker_line(reader: &mut impl BufRead) -> Result<Value, String> {
    let mut line = String::new();
    reader
        .take(MAX_WORKER_LINE)
        .read_line(&mut line)
        .map_err(|e| format!("local_tts_stdout_failed: {e}"))?;
    if !line.ends_with('\n') {
        return Err("local_tts_worker_incomplete_line".to_string());
    }
    // Windows PowerShell may emit an initial UTF-8 BOM on stdout.
    serde_json::from_str(line.trim_start_matches('\u{feff}').trim())
        .map_err(|e| format!("local_tts_invalid_json: {e}"))
}

fn run_worker_pipes(
    mut stdin: ChildStdin,
    stdout: ChildStdout,
    commands: mpsc::Receiver<String>,
    replies: mpsc::SyncSender<Result<Value, String>>,
) {
    let mut stdout = BufReader::new(stdout);
    if replies.send(read_worker_line(&mut stdout)).is_err() {
        return;
    }
    while let Ok(command) = commands.recv() {
        let response = writeln!(stdin, "{command}")
            .and_then(|_| stdin.flush())
            .map_err(|e| format!("local_tts_stdin_failed: {e}"))
            .and_then(|_| read_worker_line(&mut stdout));
        let failed = response.is_err();
        if replies.send(response).is_err() || failed {
            break;
        }
    }
}

fn spawn_warm_powershell_synth() -> Result<WarmPowershellSynth, String> {
    let ps_script = r#"
[Console]::InputEncoding = [System.Text.Encoding]::UTF8
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Speech
$synth = New-Object System.Speech.Synthesis.SpeechSynthesizer
$voices = $synth.GetInstalledVoices() | Where-Object { $_.Enabled }
$zhVoice = $voices | Where-Object { $_.VoiceInfo.Culture.Name -like 'zh-*' } | Select-Object -First 1
if ($null -ne $zhVoice) {
    $synth.SelectVoice($zhVoice.VoiceInfo.Name)
}
$readyObj = @{ ok = $true; ready = $true; voice = $synth.Voice.Name } | ConvertTo-Json -Compress
[Console]::Out.WriteLine($readyObj)
[Console]::Out.Flush()

while ($null -ne ($line = [Console]::In.ReadLine())) {
    $trimmed = $line.Trim()
    if ($trimmed.Length -eq 0) { continue }
    try {
        $req = $trimmed | ConvertFrom-Json
        if ($null -ne $req.rate) {
            $synth.Rate = [int]$req.rate
        }
        $ms = New-Object System.IO.MemoryStream
        $synth.SetOutputToWaveStream($ms)
        $synth.Speak([string]$req.text)
        $synth.SetOutputToNull()
        $b64 = [Convert]::ToBase64String($ms.ToArray())
        $ms.Dispose()
        $resp = @{ id = $req.id; ok = $true; voice = $synth.Voice.Name; wav_base64 = $b64 } | ConvertTo-Json -Compress
        [Console]::Out.WriteLine($resp)
        [Console]::Out.Flush()
    } catch {
        try { $synth.SetOutputToNull() } catch {}
        $errResp = @{ id = $req.id; ok = $false; error = $_.Exception.Message } | ConvertTo-Json -Compress
        [Console]::Out.WriteLine($errResp)
        [Console]::Out.Flush()
    }
}
"#;

    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        ps_script,
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("spawn_warm_tts_powershell_failed: {e}"))?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("warm_tts_missing_pipes".to_string());
    };
    let (commands, command_rx) = mpsc::sync_channel(1);
    let (reply_tx, replies) = mpsc::sync_channel(1);
    let mut worker = WarmPowershellSynth {
        child,
        commands,
        replies,
        selected_voice: String::new(),
        next_id: 0,
    };
    std::thread::Builder::new()
        .name("mot-tts-pipes".to_string())
        .spawn(move || run_worker_pipes(stdin, stdout, command_rx, reply_tx))
        .map_err(|e| format!("warm_tts_pipe_thread_failed: {e}"))?;
    let parsed = receive_worker_reply(&worker.replies, WORKER_READY_TIMEOUT)?;
    if parsed["ok"].as_bool() != Some(true) || parsed["ready"].as_bool() != Some(true) {
        return Err("warm_tts_invalid_ready".to_string());
    }
    worker.selected_voice = parsed["voice"]
        .as_str()
        .unwrap_or("System.Speech")
        .to_string();
    Ok(worker)
}

#[cfg(test)]
#[test]
fn local_wav_cache_keys_are_isolated_and_hits_bypass_the_worker_mutex() {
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
            let _ = tx.send(engine.synthesize_local_windows_wav(" 你好\n", 1, " voice-a "));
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
fn worker_reply_handles_timeout_eof_and_unmatched_ids() {
    let (_tx, rx) = mpsc::sync_channel(1);
    assert_eq!(
        receive_worker_reply(&rx, Duration::ZERO).unwrap_err(),
        "local_tts_worker_timeout"
    );
    assert!(read_worker_line(&mut &b"{\"ok\":true}"[..]).is_err());
    assert!(
        read_worker_line(&mut &b"{\"ok\":true}\n"[..]).unwrap()["ok"]
            .as_bool()
            .unwrap()
    );
    assert!(validate_synth_reply(json!({"ok":true, "id":1}), 2).is_err());
    assert!(validate_synth_reply(json!({"ok":false, "id":2}), 2).is_ok());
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

    let agent = cloud_voice_agent(&cfg.provider);
    let mut req = agent.post(&url).set("Content-Type", "application/json");
    if !cfg.cloud_api_key.trim().is_empty() {
        req = req.set(
            "Authorization",
            &format!("Bearer {}", cfg.cloud_api_key.trim()),
        );
    }
    let resp = req
        .send_string(&body.to_string())
        .map_err(|e| format!("cloud_tts_http_failed: {e}"))?;
    let mut wav_bytes = Vec::new();
    resp.into_reader()
        .take(16 << 20)
        .read_to_end(&mut wav_bytes)
        .map_err(|e| format!("cloud_tts_read_failed: {e}"))?;
    if wav_bytes.len() < 44 || &wav_bytes[..4] != b"RIFF" {
        return Err("cloud_tts_response_not_wav".to_string());
    }
    Ok((wav_bytes, format!("cloud-openai-tts/{model}/{voice}")))
}
