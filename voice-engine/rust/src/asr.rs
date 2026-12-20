//! Plan A Dual-Source Speech Recognition (ASR):
//! 1. Cloud Configurable OpenAI-Compatible STT (`/audio/transcriptions` multipart OR `/chat/completions` `input_audio`),
//!    ported from `Neuro\Talk\crates\talk-client\src\lib.rs`.
//! 2. Local Zero-Config Real-Time Streaming Sherpa-ONNX Worker (`talk-local-asr-sherpa.exe` + `zipformer-zh-en-punct-int8-480ms`),
//!    auto-discovered from `%LOCALAPPDATA%\Talk` (or custom path) and supervised over loopback WebSocket,
//!    ported from `Neuro\Talk\crates\talk-client\src\streaming_asr.rs`.
//! 3. Windows `System.Speech.Recognition` fallback if neither Cloud STT nor Sherpa-ONNX exists.

#[cfg(test)]
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
#[cfg(test)]
use base64::Engine;
use serde::{Deserialize, Serialize};
#[cfg(test)]
use serde_json::Value;
use std::io;
#[cfg(test)]
use std::io::Read;
#[cfg(test)]
use std::net::TcpListener;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::Child;
#[cfg(test)]
use std::process::{Command, Stdio};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};
#[cfg(test)]
use tungstenite::{Message, WebSocket};

mod bundle;
mod cloud;
mod launch;
#[cfg(windows)]
mod peer;
mod pinned;
mod stream;
pub use bundle::{discover_local_sherpa_bundle, DiscoveredSherpaBundle};
pub use cloud::{transcribe_cloud_openai, transcribe_windows_sapi_fallback};
#[cfg(test)]
use launch::allocate_ephemeral_port;
use launch::{connect_sherpa_tcp, start_sherpa_worker};
pub(crate) use pinned::VERSION as SHERPA_BUNDLE_VERSION;
pub use stream::SherpaStreamSession;
#[cfg(test)]
use stream::SHERPA_TAIL_SILENCE;
use stream::{SHERPA_BATCH_CHUNK_SAMPLES, SHERPA_FRAME_SAMPLES};

// Loading the installed ONNX model can take over 10 s under CPU contention.
const SHERPA_LISTEN_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AsrConfig {
    /// `"auto"` (Cloud if configured -> Local Sherpa-ONNX -> Windows SAPI), `"local"`, or `"cloud"`
    pub provider: String,
    pub cloud_base_url: String,
    pub cloud_api_key: String,
    pub cloud_model: String,
    /// `"audio_transcriptions"` or `"chat_completions_audio"`
    pub cloud_api_style: String,
    pub language: String,
    pub sherpa_worker_path: Option<String>,
    pub sherpa_model_dir: Option<String>,
}

impl Default for AsrConfig {
    fn default() -> Self {
        Self {
            provider: "auto".to_string(),
            cloud_base_url: String::new(),
            cloud_api_key: String::new(),
            cloud_model: "whisper-1".to_string(),
            cloud_api_style: "audio_transcriptions".to_string(),
            language: "zh".to_string(),
            sherpa_worker_path: None,
            sherpa_model_dir: None,
        }
    }
}

impl AsrConfig {
    pub(crate) fn requires_sherpa(&self) -> bool {
        bundle::explicit(
            self.sherpa_worker_path.as_deref(),
            self.sherpa_model_dir.as_deref(),
        )
    }

    pub fn cloud_is_configured(&self) -> bool {
        !self.cloud_base_url.trim().is_empty()
    }

    pub(crate) fn cloud_first(&self) -> bool {
        let provider = self.provider.trim();
        provider.eq_ignore_ascii_case("cloud")
            || (!provider.eq_ignore_ascii_case("local") && self.cloud_is_configured())
    }

    /// Compare only an effective upload route. Saving unused cloud settings in
    /// local mode or retaining the same key is not a new audio destination.
    pub(crate) fn upload_changed(&self, next: &Self) -> bool {
        self.cloud_first() != next.cloud_first()
            || (self.cloud_first()
                && (self.cloud_base_url != next.cloud_base_url
                    || self.cloud_api_key != next.cloud_api_key
                    || self.cloud_api_style != next.cloud_api_style
                    || self.cloud_model != next.cloud_model))
    }
}

struct RunningSherpaChild {
    child: Child,
    port: u16,
    bundle: DiscoveredSherpaBundle,
    startup_deadline: Option<Instant>,
    requested_worker: Option<PathBuf>,
    requested_model_dir: Option<PathBuf>,
    verified: Option<Vec<std::fs::File>>,
    ready: Arc<AtomicBool>,
}

struct SherpaEndpoint {
    #[cfg(windows)]
    pinned: bool,
    ready: Arc<AtomicBool>,
    port: u16,
    pid: u32,
    bundle: DiscoveredSherpaBundle,
    startup_deadline: Option<Instant>,
}

impl SherpaEndpoint {
    fn snapshot(running: &RunningSherpaChild) -> Self {
        Self {
            #[cfg(windows)]
            pinned: running.verified.is_some(),
            ready: Arc::clone(&running.ready),
            port: running.port,
            pid: running.child.id(),
            bundle: running.bundle.clone(),
            startup_deadline: running.startup_deadline,
        }
    }

    fn matches(&self, running: &RunningSherpaChild) -> bool {
        running.port == self.port
            && running.child.id() == self.pid
            && Arc::ptr_eq(&running.ready, &self.ready)
    }
}

impl Drop for RunningSherpaChild {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Supervises a single warm `talk-local-asr-sherpa.exe` loopback WebSocket worker.
pub struct LocalSherpaSupervisor {
    inner: Mutex<Option<RunningSherpaChild>>,
}

impl Default for LocalSherpaSupervisor {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalSherpaSupervisor {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(None),
        }
    }

    // Never block a subtitle poll behind hashing or a restart. Readiness is
    // tied to an inference on this particular still-running child.
    pub(crate) fn live_status(&self) -> Option<(String, bool, bool)> {
        let mut guard = self.inner.try_lock().ok()?;
        let running = guard.as_mut()?;
        if !matches!(running.child.try_wait(), Ok(None)) {
            return None;
        }
        Some((
            running.bundle.model_id.clone(),
            running.ready.load(Ordering::Acquire),
            running.verified.is_some(),
        ))
    }

    /// Starts or reuses the process. Only inference establishes readiness.
    pub fn ensure_started(
        &self,
        override_worker: Option<&str>,
        override_model_dir: Option<&str>,
    ) -> Result<(u16, DiscoveredSherpaBundle), String> {
        let (endpoint, _) = self.ensure_endpoint(
            override_worker,
            override_model_dir,
            &mut start_sherpa_worker,
        )?;
        Ok((endpoint.port, endpoint.bundle))
    }

    fn ensure_endpoint(
        &self,
        override_worker: Option<&str>,
        override_model_dir: Option<&str>,
        start: &mut impl FnMut(Option<&str>, Option<&str>) -> Result<RunningSherpaChild, String>,
    ) -> Result<(SherpaEndpoint, bool), String> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| "sherpa_supervisor_lock_poisoned".to_string())?;

        let mut replaced_cold = false;
        if let Some(running) = guard.as_mut().filter(|running| {
            override_worker.map(Path::new) == running.requested_worker.as_deref()
                && override_model_dir.map(Path::new) == running.requested_model_dir.as_deref()
        }) {
            if running
                .child
                .try_wait()
                .map_err(|e| format!("sherpa_worker_status_failed: {e}"))?
                .is_none()
            {
                return Ok((SherpaEndpoint::snapshot(running), false));
            }
            // A worker started synchronously may exit before the warm-up
            // thread takes over. Replacing it already uses the one cold retry.
            replaced_cold = running.startup_deadline.is_some();
        }
        *guard = None;
        let running = guard.insert(start(override_worker, override_model_dir)?);
        Ok((SherpaEndpoint::snapshot(running), replaced_cold))
    }

    /// An optional preview must not queue a recording behind a cold load,
    /// hash or respawn, even if the cloud route might later need a fallback.
    pub(crate) fn warm_preview(
        &self,
        cfg: &AsrConfig,
        session_id: &str,
    ) -> Result<Option<SherpaStreamSession>, String> {
        let endpoint = {
            let mut guard = match self.inner.try_lock() {
                Ok(guard) => guard,
                Err(std::sync::TryLockError::WouldBlock) => return Ok(None),
                Err(_) => return Err("sherpa_supervisor_lock_poisoned".into()),
            };
            let Some(running) = guard.as_mut() else {
                return Ok(None);
            };
            if running.startup_deadline.is_some()
                || !running.ready.load(Ordering::Acquire)
                || cfg.sherpa_worker_path.as_deref().map(Path::new)
                    != running.requested_worker.as_deref()
                || cfg.sherpa_model_dir.as_deref().map(Path::new)
                    != running.requested_model_dir.as_deref()
                || running
                    .child
                    .try_wait()
                    .map_err(|e| format!("sherpa_worker_status_failed: {e}"))?
                    .is_some()
            {
                return Ok(None);
            }
            SherpaEndpoint::snapshot(running)
        };
        let mut stream = self.connect_endpoint(&endpoint, session_id, &|| true)?;
        if !cfg.cloud_first() {
            // A local capture will use this stream's final, not just its preview.
            stream.ready = Some(endpoint.ready);
        }
        Ok(Some(stream))
    }

    fn connect_endpoint(
        &self,
        endpoint: &SherpaEndpoint,
        session_id: &str,
        active: &dyn Fn() -> bool,
    ) -> Result<SherpaStreamSession, String> {
        let tcp = match endpoint.startup_deadline {
            Some(deadline) => self.connect_starting_child(endpoint, deadline, active)?,
            None => connect_sherpa_tcp(endpoint.port, Duration::from_secs(2))
                .map_err(|e| format!("sherpa_tcp_connect_failed: {e}"))?,
        };
        #[cfg(windows)]
        if endpoint.pinned {
            peer::verify(&tcp, endpoint.pid)?;
            self.check_starting_child(endpoint)?;
        }
        let stream = SherpaStreamSession::start_websocket(
            tcp,
            endpoint.port,
            session_id,
            &endpoint.bundle.model_id,
        )?;
        if endpoint.startup_deadline.is_some() {
            let mut guard = self
                .inner
                .lock()
                .map_err(|_| "sherpa_supervisor_lock_poisoned")?;
            if let Some(running) = guard.as_mut().filter(|running| endpoint.matches(running)) {
                running.startup_deadline = None;
            }
        }
        Ok(stream)
    }

    fn connect_starting_child(
        &self,
        endpoint: &SherpaEndpoint,
        deadline: Instant,
        active: &dyn Fn() -> bool,
    ) -> Result<TcpStream, String> {
        // Every successful TCP connection is immediately upgraded and used by
        // the actual session. Only a worker still starting gets listen retries.
        loop {
            if !active() {
                return Err("sherpa_capture_canceled".into());
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err("sherpa_worker_listen_timeout".to_string());
            }
            match connect_sherpa_tcp(endpoint.port, remaining.min(Duration::from_millis(80))) {
                Ok(tcp) => return Ok(tcp),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::ConnectionRefused | io::ErrorKind::TimedOut
                    ) =>
                {
                    self.check_starting_child(endpoint)?;
                    std::thread::sleep(Duration::from_millis(45).min(remaining));
                }
                Err(e) => return Err(format!("sherpa_tcp_connect_failed: {e}")),
            }
        }
    }

    fn check_starting_child(&self, endpoint: &SherpaEndpoint) -> Result<(), String> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| "sherpa_supervisor_lock_poisoned".to_string())?;
        let running = guard
            .as_mut()
            .filter(|running| endpoint.matches(running))
            .ok_or_else(|| "sherpa_worker_replaced_during_startup".to_string())?;
        match running.child.try_wait() {
            Ok(None) => Ok(()),
            Ok(Some(status)) => Err(format!("sherpa_worker_exited_during_startup: {status}")),
            Err(e) => Err(format!("sherpa_worker_status_failed: {e}")),
        }
    }

    fn open_stream_recovering(
        &self,
        override_worker: Option<&str>,
        override_model_dir: Option<&str>,
        session_id: &str,
        active: &dyn Fn() -> bool,
        mut start: impl FnMut(Option<&str>, Option<&str>) -> Result<RunningSherpaChild, String>,
    ) -> Result<(SherpaStreamSession, SherpaEndpoint), String> {
        for attempt in 0..2 {
            if !active() {
                return Err("sherpa_capture_canceled".into());
            }
            let (endpoint, replaced_cold) =
                self.ensure_endpoint(override_worker, override_model_dir, &mut start)?;
            match self.connect_endpoint(&endpoint, session_id, active) {
                Ok(mut stream) => {
                    stream.ready = Some(Arc::clone(&endpoint.ready));
                    return Ok((stream, endpoint));
                }
                Err(err) => {
                    // A canceled foreground wait must never retire the boot worker.
                    if !active() {
                        return Err("sherpa_capture_canceled".into());
                    }
                    let startup_expired = endpoint
                        .startup_deadline
                        .is_some_and(|deadline| Instant::now() >= deadline);
                    if let Ok(mut guard) = self.inner.lock() {
                        let should_stop = guard.as_ref().is_some_and(|running| {
                            endpoint.matches(running)
                                && running.startup_deadline == endpoint.startup_deadline
                        });
                        if should_stop {
                            *guard = None;
                        }
                    }
                    // A live worker that exhausted the cold listen window should
                    // not make the same request wait through a second full load.
                    if attempt == 1 || replaced_cold || startup_expired {
                        return Err(err);
                    }
                    eprintln!("[mot-voiced] retrying local Sherpa-ONNX session ({err})");
                }
            }
        }
        unreachable!("the second Sherpa connection attempt returns")
    }

    pub fn warm_up_inference(
        &self,
        override_worker: Option<&str>,
        override_model_dir: Option<&str>,
    ) -> Result<(u16, DiscoveredSherpaBundle), String> {
        self.warm_up_with(override_worker, override_model_dir, start_sherpa_worker)
    }

    fn warm_up_with(
        &self,
        override_worker: Option<&str>,
        override_model_dir: Option<&str>,
        start: impl FnMut(Option<&str>, Option<&str>) -> Result<RunningSherpaChild, String>,
    ) -> Result<(u16, DiscoveredSherpaBundle), String> {
        let (mut stream, endpoint) = self.open_stream_recovering(
            override_worker,
            override_model_dir,
            "warmup-boot",
            &|| true,
            start,
        )?;
        stream.push_pcm16(&[0; SHERPA_FRAME_SAMPLES])?;
        stream.finish_inner(true)?;
        Ok((endpoint.port, endpoint.bundle))
    }

    pub fn open_stream(
        &self,
        cfg: &AsrConfig,
        session_id: &str,
    ) -> Result<SherpaStreamSession, String> {
        self.open_stream_while(cfg, session_id, &|| true)
    }

    pub(crate) fn open_stream_while(
        &self,
        cfg: &AsrConfig,
        session_id: &str,
        active: &dyn Fn() -> bool,
    ) -> Result<SherpaStreamSession, String> {
        self.open_stream_recovering(
            cfg.sherpa_worker_path.as_deref(),
            cfg.sherpa_model_dir.as_deref(),
            session_id,
            active,
            start_sherpa_worker,
        )
        .map(|(stream, _)| stream)
    }

    /// Recognizes a complete `16kHz` mono `i16` buffer via the streaming Sherpa worker.
    pub fn transcribe_pcm16_batch(
        &self,
        cfg: &AsrConfig,
        session_id: &str,
        pcm_16k: &[i16],
        mut on_partial: impl FnMut(&str),
    ) -> Result<(String, String), String> {
        let mut sess = self.open_stream(cfg, session_id)?;
        let model_id = sess.model_id.clone();
        for chunk in pcm_16k.chunks(SHERPA_BATCH_CHUNK_SAMPLES) {
            if let Some(partial) = sess.push_pcm16(chunk)? {
                on_partial(&partial);
            }
        }
        let final_text = sess.finish()?;
        Ok((final_text, format!("sherpa-onnx/{model_id}")))
    }
}

#[cfg(test)]
mod supervisor_tests;
