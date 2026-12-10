//! Plan A Dual-Source Speech Recognition (ASR):
//! 1. Cloud Configurable OpenAI-Compatible STT (`/audio/transcriptions` multipart OR `/chat/completions` `input_audio`),
//!    ported from `Neuro\Talk\crates\talk-client\src\lib.rs`.
//! 2. Local Zero-Config Real-Time Streaming Sherpa-ONNX Worker (`talk-local-asr-sherpa.exe` + `zipformer-zh-en-punct-int8-480ms`),
//!    auto-discovered from `%LOCALAPPDATA%\Talk` (or custom path) and supervised over loopback WebSocket,
//!    ported from `Neuro\Talk\crates\talk-client\src\streaming_asr.rs`.
//! 3. Zero-Dependency Warm Windows `System.Speech.Recognition` fallback if neither Cloud STT nor Sherpa-ONNX exists.

use crate::audio_io::{encode_mono_16khz_wav, TARGET_ASR_SAMPLE_RATE_HZ};
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Read};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket};

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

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
    pub fn cloud_is_configured(&self) -> bool {
        !self.cloud_base_url.trim().is_empty()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DiscoveredSherpaBundle {
    pub worker_exe: PathBuf,
    pub model_dir: PathBuf,
    pub model_id: String,
    pub model_family: String, // "transducer" | "paraformer"
    pub tokens: PathBuf,
    pub encoder: PathBuf,
    pub decoder: PathBuf,
    pub joiner: Option<PathBuf>,
}

/// Automatically discovers `%LOCALAPPDATA%\Talk\runtime\*\talk-local-asr-sherpa.exe` and
/// `%LOCALAPPDATA%\Talk\models\sherpa-onnx\*` (or explicit overrides).
pub fn discover_local_sherpa_bundle(
    override_worker: Option<&str>,
    override_model_dir: Option<&str>,
) -> Option<DiscoveredSherpaBundle> {
    let worker_exe = find_sherpa_worker_exe(override_worker)?;
    let model_roots = candidate_sherpa_model_dirs(override_model_dir);
    for dir in model_roots {
        if let Some(bundle) = inspect_sherpa_model_dir(&worker_exe, &dir) {
            return Some(bundle);
        }
    }
    None
}

fn find_sherpa_worker_exe(override_worker: Option<&str>) -> Option<PathBuf> {
    if let Some(raw) = override_worker.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(raw);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(env_p) = std::env::var("MOT_SHERPA_WORKER_EXE") {
        let p = PathBuf::from(env_p.trim());
        if p.is_file() {
            return Some(p);
        }
    }

    let mut roots = Vec::new();
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        roots.push(PathBuf::from(&local_app).join("Talk").join("runtime"));
        roots.push(PathBuf::from(&local_app).join("Mot").join("runtime"));
    }
    roots.push(PathBuf::from(r"C:\Users\vmjcv\AppData\Local\Talk\runtime"));

    for root in roots {
        if !root.is_dir() {
            continue;
        }
        let direct = root.join("talk-local-asr-sherpa.exe");
        if direct.is_file() {
            return Some(direct);
        }
        if let Ok(entries) = fs::read_dir(&root) {
            for entry in entries.flatten() {
                let candidate = entry.path().join("talk-local-asr-sherpa.exe");
                let dll = entry.path().join("sherpa-onnx-c-api.dll");
                if candidate.is_file() && dll.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn candidate_sherpa_model_dirs(override_model_dir: Option<&str>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(raw) = override_model_dir.map(str::trim).filter(|s| !s.is_empty()) {
        out.push(PathBuf::from(raw));
    }
    if let Ok(env_d) = std::env::var("MOT_SHERPA_MODEL_DIR") {
        if !env_d.trim().is_empty() {
            out.push(PathBuf::from(env_d.trim()));
        }
    }

    let mut bases = Vec::new();
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        bases.push(
            PathBuf::from(&local_app)
                .join("Talk")
                .join("models")
                .join("sherpa-onnx"),
        );
        bases.push(
            PathBuf::from(&local_app)
                .join("Mot")
                .join("models")
                .join("sherpa-onnx"),
        );
    }
    bases.push(PathBuf::from(
        r"C:\Users\vmjcv\AppData\Local\Talk\models\sherpa-onnx",
    ));

    // Preferred model priority: 480ms punctuated bilingual zipformer first!
    let preferred_names = [
        "zipformer-zh-en-punct-int8-480ms",
        "sherpa-onnx-streaming-zipformer-ar_en_id_ja_ru_th_vi_zh-2025-02-10",
        "paraformer-bilingual-zh-en",
    ];
    for base in &bases {
        for name in &preferred_names {
            let p = base.join(name);
            if p.is_dir() && !out.contains(&p) {
                out.push(p);
            }
        }
        if let Ok(entries) = fs::read_dir(base) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() && !out.contains(&p) {
                    out.push(p);
                }
            }
        }
    }
    out
}

fn inspect_sherpa_model_dir(worker_exe: &Path, dir: &Path) -> Option<DiscoveredSherpaBundle> {
    let tokens = dir.join("tokens.txt");
    if !tokens.is_file() {
        return None;
    }
    let files: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("onnx"))
        .collect();

    let pick_onnx = |needle: &str, prefer_int8: bool| -> Option<PathBuf> {
        let mut matches: Vec<PathBuf> = files
            .iter()
            .filter(|p| {
                p.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|n| n.to_ascii_lowercase().contains(needle))
            })
            .cloned()
            .collect();
        matches.sort_by_key(|p| {
            let is_int8 = p
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.contains("int8"));
            if prefer_int8 {
                !is_int8
            } else {
                is_int8
            }
        });
        matches.into_iter().next()
    };

    let encoder = pick_onnx("encoder", true)?;
    let decoder = pick_onnx("decoder", false).or_else(|| pick_onnx("decoder", true))?;
    let joiner = pick_onnx("joiner", true);
    let model_family = if joiner.is_some() {
        "transducer".to_string()
    } else {
        "paraformer".to_string()
    };
    let model_id = dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("sherpa-online-model")
        .to_string();

    Some(DiscoveredSherpaBundle {
        worker_exe: worker_exe.to_path_buf(),
        model_dir: dir.to_path_buf(),
        model_id,
        model_family,
        tokens,
        encoder,
        decoder,
        joiner,
    })
}

struct RunningSherpaChild {
    child: Child,
    port: u16,
    bundle: DiscoveredSherpaBundle,
    startup_deadline: Option<Instant>,
    requested_worker: Option<PathBuf>,
    requested_model_dir: Option<PathBuf>,
}

struct SherpaEndpoint {
    port: u16,
    pid: u32,
    bundle: DiscoveredSherpaBundle,
    startup_deadline: Option<Instant>,
}

impl SherpaEndpoint {
    fn matches(&self, running: &RunningSherpaChild) -> bool {
        running.port == self.port && running.child.id() == self.pid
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

    /// Starts or reuses the process. A real streaming connection establishes readiness.
    pub fn ensure_started(
        &self,
        override_worker: Option<&str>,
        override_model_dir: Option<&str>,
    ) -> Result<(u16, DiscoveredSherpaBundle), String> {
        let endpoint = self.ensure_endpoint(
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
    ) -> Result<SherpaEndpoint, String> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| "sherpa_supervisor_lock_poisoned".to_string())?;

        let matches_override = |requested, actual: &Path, previous: Option<&Path>| {
            override_path(requested).is_none_or(|path| path == actual || Some(path) == previous)
        };
        let reusable = guard.as_mut().is_some_and(|running| {
            matches!(running.child.try_wait(), Ok(None))
                && matches_override(
                    override_worker,
                    &running.bundle.worker_exe,
                    running.requested_worker.as_deref(),
                )
                && matches_override(
                    override_model_dir,
                    &running.bundle.model_dir,
                    running.requested_model_dir.as_deref(),
                )
        });
        if !reusable {
            *guard = None;
            *guard = Some(start(override_worker, override_model_dir)?);
        }
        let running = guard.as_ref().expect("a worker was reused or started");
        Ok(SherpaEndpoint {
            port: running.port,
            pid: running.child.id(),
            bundle: running.bundle.clone(),
            startup_deadline: running.startup_deadline,
        })
    }

    fn connect_endpoint(
        &self,
        endpoint: &SherpaEndpoint,
        session_id: &str,
    ) -> Result<SherpaStreamSession, String> {
        let Some(deadline) = endpoint.startup_deadline else {
            return SherpaStreamSession::connect(
                endpoint.port,
                session_id,
                &endpoint.bundle.model_id,
            );
        };
        // Every successful TCP connection is immediately upgraded and used by
        // the actual session. Only a worker still starting gets listen retries.
        let tcp = loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err("sherpa_worker_listen_timeout".to_string());
            }
            match connect_sherpa_tcp(endpoint.port, remaining.min(Duration::from_millis(80))) {
                Ok(tcp) => break tcp,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::ConnectionRefused | io::ErrorKind::TimedOut
                    ) =>
                {
                    if !self.inner.lock().ok().is_some_and(|mut guard| {
                        guard.as_mut().is_some_and(|running| {
                            endpoint.matches(running)
                                && matches!(running.child.try_wait(), Ok(None))
                        })
                    }) {
                        return Err("sherpa_worker_exited_or_replaced_during_startup".to_string());
                    }
                    std::thread::sleep(Duration::from_millis(45).min(remaining));
                }
                Err(e) => return Err(format!("sherpa_tcp_connect_failed: {e}")),
            }
        };
        let stream = SherpaStreamSession::start_websocket(
            tcp,
            endpoint.port,
            session_id,
            &endpoint.bundle.model_id,
        )?;
        if let Ok(mut guard) = self.inner.lock() {
            if let Some(running) = guard.as_mut().filter(|running| endpoint.matches(running)) {
                running.startup_deadline = None;
            }
        }
        Ok(stream)
    }

    fn open_stream_recovering(
        &self,
        override_worker: Option<&str>,
        override_model_dir: Option<&str>,
        session_id: &str,
        mut start: impl FnMut(Option<&str>, Option<&str>) -> Result<RunningSherpaChild, String>,
    ) -> Result<(SherpaStreamSession, SherpaEndpoint), String> {
        for attempt in 0..2 {
            let endpoint = self.ensure_endpoint(override_worker, override_model_dir, &mut start)?;
            match self.connect_endpoint(&endpoint, session_id) {
                Ok(stream) => return Ok((stream, endpoint)),
                Err(err) => {
                    if let Ok(mut guard) = self.inner.lock() {
                        if guard
                            .as_ref()
                            .is_some_and(|running| endpoint.matches(running))
                        {
                            *guard = None;
                        }
                    }
                    if attempt == 1 {
                        return Err(err);
                    }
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
        let (mut stream, endpoint) =
            self.open_stream_recovering(override_worker, override_model_dir, "warmup-boot", start)?;
        stream.push_pcm16(&[0; SHERPA_FRAME_SAMPLES])?;
        stream.finish_inner(true)?;
        Ok((endpoint.port, endpoint.bundle))
    }

    pub fn open_stream(
        &self,
        cfg: &AsrConfig,
        session_id: &str,
    ) -> Result<SherpaStreamSession, String> {
        self.open_stream_recovering(
            cfg.sherpa_worker_path.as_deref(),
            cfg.sherpa_model_dir.as_deref(),
            session_id,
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

fn override_path(path: Option<&str>) -> Option<&Path> {
    path.map(str::trim)
        .filter(|path| !path.is_empty())
        .map(Path::new)
}

fn start_sherpa_worker(
    override_worker: Option<&str>,
    override_model_dir: Option<&str>,
) -> Result<RunningSherpaChild, String> {
    let bundle = discover_local_sherpa_bundle(override_worker, override_model_dir)
        .ok_or_else(|| "local_sherpa_bundle_not_found".to_string())?;
    let port = allocate_ephemeral_port()?;
    let bind_addr = format!("127.0.0.1:{port}");
    let threads = std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 4))
        .unwrap_or(2);
    let mut cmd = Command::new(&bundle.worker_exe);
    if let Some(parent) = bundle.worker_exe.parent() {
        cmd.current_dir(parent);
    }
    cmd.arg("--bind")
        .arg(&bind_addr)
        .arg("--mode")
        .arg("sherpa-online")
        .arg("--engine")
        .arg("sherpa-onnx")
        .arg("--model")
        .arg(&bundle.model_id)
        .arg("--model-family")
        .arg(&bundle.model_family)
        .arg("--tokens")
        .arg(&bundle.tokens)
        .arg("--encoder")
        .arg(&bundle.encoder)
        .arg("--decoder")
        .arg(&bundle.decoder)
        .arg("--sample-rate-hz")
        .arg(TARGET_ASR_SAMPLE_RATE_HZ.to_string())
        .arg("--num-threads")
        .arg(threads.to_string())
        .arg("--enable-endpoint=false")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(ref joiner) = bundle.joiner {
        cmd.arg("--joiner").arg(joiner);
    }
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let child = cmd
        .spawn()
        .map_err(|e| format!("spawn_sherpa_worker_failed: {e}"))?;
    Ok(RunningSherpaChild {
        child,
        port,
        bundle,
        startup_deadline: Some(Instant::now() + Duration::from_secs(10)),
        // Discovery can fall back if an explicit path is unavailable. Reusing the
        // result for an unchanged override avoids killing it for each utterance.
        requested_worker: override_path(override_worker).map(Path::to_path_buf),
        requested_model_dir: override_path(override_model_dir).map(Path::to_path_buf),
    })
}

fn connect_sherpa_tcp(port: u16, timeout: Duration) -> io::Result<TcpStream> {
    TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), timeout)
}

fn allocate_ephemeral_port() -> Result<u16, String> {
    let listener =
        TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind_ephemeral_port_failed: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("local_addr_failed: {e}"))?
        .port();
    drop(listener);
    Ok(port)
}

#[cfg(test)]
mod supervisor_tests {
    use super::*;

    #[test]
    fn sherpa_worker_fixture_child() {
        if std::env::var_os("MOT_TEST_SHERPA_LIVENESS_CHILD").is_some() {
            let _ = io::stdin().read(&mut [0]);
        }
    }

    fn fixture_worker(port: u16, startup_deadline: Option<Instant>) -> RunningSherpaChild {
        let exe = std::env::current_exe().unwrap();
        let child = Command::new(&exe)
            .args([
                "--exact",
                "asr::supervisor_tests::sherpa_worker_fixture_child",
            ])
            .env("MOT_TEST_SHERPA_LIVENESS_CHILD", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        RunningSherpaChild {
            child,
            port,
            startup_deadline,
            requested_worker: None,
            requested_model_dir: None,
            bundle: DiscoveredSherpaBundle {
                worker_exe: exe,
                model_dir: PathBuf::from("fixture-model"),
                model_id: "fixture".into(),
                model_family: "transducer".into(),
                tokens: PathBuf::new(),
                encoder: PathBuf::new(),
                decoder: PathBuf::new(),
                joiner: None,
            },
        }
    }

    fn accept_ws(listener: &TcpListener) -> WebSocket<TcpStream> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match listener.accept() {
                Ok((tcp, _)) => {
                    tcp.set_nonblocking(false).unwrap();
                    tcp.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                    tcp.set_write_timeout(Some(Duration::from_secs(3))).unwrap();
                    return tungstenite::accept(tcp).expect("no raw TCP probe before handshake");
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => panic!("expected Sherpa session: {e}"),
            }
        }
    }

    fn read_json(ws: &mut WebSocket<TcpStream>) -> Value {
        serde_json::from_str(ws.read().unwrap().into_text().unwrap().as_str()).unwrap()
    }

    #[test]
    fn batch_asr_sends_coalesced_audio_then_unchanged_silence_tail() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let supervisor = LocalSherpaSupervisor::new();
        *supervisor.inner.lock().unwrap() = Some(fixture_worker(port, None));
        let server = std::thread::spawn(move || {
            let mut ws = accept_ws(&listener);
            assert_eq!(read_json(&mut ws)["session_id"], "batch");
            ws.send(Message::Text(r#"{"type":"ready"}"#.into()))
                .unwrap();
            for (sequence, (count, sample)) in
                [(6_400, 123i16), (6_400, -125), (37, 512), (5_760, 0)]
                    .into_iter()
                    .enumerate()
            {
                let frame = read_json(&mut ws);
                assert_eq!(frame["type"], "audio");
                assert_eq!(frame["sequence"], sequence);
                let bytes = BASE64_STANDARD
                    .decode(frame["pcm_base64"].as_str().unwrap())
                    .unwrap();
                assert_eq!(bytes.len(), count * 2);
                assert!(bytes.chunks_exact(2).all(|pcm| pcm == sample.to_le_bytes()));
            }
            assert_eq!(read_json(&mut ws)["type"], "stop");
            ws.send(Message::Text(
                r#"{"type":"final","text":"recognized"}"#.into(),
            ))
            .unwrap();
        });
        let mut pcm = vec![123; 6_400];
        pcm.resize(12_800, -125);
        pcm.resize(12_837, 512);
        let (text, engine) = supervisor
            .transcribe_pcm16_batch(&AsrConfig::default(), "batch", &pcm, |_| {})
            .unwrap();
        server.join().unwrap();
        assert_eq!(text, "recognized");
        assert_eq!(engine, "sherpa-onnx/fixture");
    }

    #[test]
    fn closed_cached_port_respawns_once_and_boot_warmup_uses_real_inference_session() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let closed_port = allocate_ephemeral_port().unwrap();
        let supervisor = LocalSherpaSupervisor::new();
        let old_worker = fixture_worker(closed_port, None);
        let old_pid = old_worker.child.id();
        *supervisor.inner.lock().unwrap() = Some(old_worker);
        let server = std::thread::spawn(move || {
            let mut first = accept_ws(&listener);
            assert_eq!(read_json(&mut first)["session_id"], "recover");
            first
                .send(Message::Text(r#"{"type":"ready"}"#.into()))
                .unwrap();
            assert_eq!(read_json(&mut first)["type"], "cancel");

            let mut warm = accept_ws(&listener);
            let start = read_json(&mut warm);
            assert_eq!(start["type"], "start");
            assert_eq!(start["session_id"], "warmup-boot");
            warm.send(Message::Text(r#"{"type":"ready"}"#.into()))
                .unwrap();
            for (sequence, samples) in [(0, SHERPA_FRAME_SAMPLES), (1, SHERPA_TAIL_SILENCE.len())] {
                let audio = read_json(&mut warm);
                assert_eq!(audio["type"], "audio");
                assert_eq!(audio["sequence"], sequence);
                assert_eq!(
                    BASE64_STANDARD
                        .decode(audio["pcm_base64"].as_str().unwrap())
                        .unwrap(),
                    vec![0; samples * 2]
                );
            }
            assert_eq!(read_json(&mut warm)["type"], "stop");
            warm.send(Message::Text(r#"{"type":"final","text":""}"#.into()))
                .unwrap();
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
        });
        let mut respawns = 0;
        let (stream, endpoint) = supervisor
            .open_stream_recovering(None, None, "recover", |_, _| {
                respawns += 1;
                Ok(fixture_worker(
                    port,
                    Some(Instant::now() + Duration::from_secs(3)),
                ))
            })
            .unwrap();
        assert_eq!(respawns, 1);
        assert_ne!(endpoint.pid, old_pid);
        assert_eq!(endpoint.port, port);
        stream.cancel();
        let (warm_port, bundle) = supervisor
            .warm_up_with(None, None, |_, _| panic!("warm worker should not respawn"))
            .unwrap();
        assert_eq!(warm_port, port);
        assert_eq!(bundle.model_id, "fixture");
        server.join().unwrap();
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum SherpaServerMsg {
    Ready {},
    Partial {
        #[serde(default)]
        text: String,
    },
    Final {
        #[serde(default)]
        text: String,
    },
    #[serde(alias = "cancelled")]
    Canceled {},
    Error {
        #[serde(default)]
        message: String,
    },
}

const SHERPA_FRAME_SAMPLES: usize = 1_280;
// In-memory batches poll for a partial once per 400ms of submitted audio.
const SHERPA_BATCH_CHUNK_SAMPLES: usize = SHERPA_FRAME_SAMPLES * 5;
static SHERPA_TAIL_SILENCE: [i16; 5_760] = [0; 5_760];

struct SherpaAudioFrame {
    pcm_bytes: Vec<u8>,
    text: String,
    session_suffix: String,
}

impl SherpaAudioFrame {
    fn new(session_id: &str) -> Self {
        let session_json = serde_json::to_string(session_id).expect("serializing a JSON string");
        let session_suffix = format!(",\"session_id\":{session_json},\"type\":\"audio\"}}");
        Self {
            pcm_bytes: Vec::with_capacity(SHERPA_FRAME_SAMPLES * 2),
            text: String::with_capacity(
                64 + session_suffix.len() + (SHERPA_FRAME_SAMPLES * 2).div_ceil(3) * 4,
            ),
            session_suffix,
        }
    }

    fn encode(&mut self, sequence: u64, pcm: &[i16]) -> &str {
        self.pcm_bytes.resize(pcm.len() * 2, 0);
        for (out, &sample) in self.pcm_bytes.chunks_exact_mut(2).zip(pcm) {
            out.copy_from_slice(&sample.to_le_bytes());
        }
        self.text.clear();
        self.text.push_str("{\"pcm_base64\":\"");
        // Standard Base64 is already JSON-string-safe. Append it straight into the frame.
        BASE64_STANDARD.encode_string(&self.pcm_bytes, &mut self.text);
        write!(self.text, "\",\"sequence\":{sequence}").expect("writing to a String");
        self.text.push_str(&self.session_suffix);
        &self.text
    }
}

#[cfg(test)]
fn encode_audio_frame_reference(session_id: &str, sequence: u64, pcm: &[i16]) -> String {
    let mut bytes = Vec::with_capacity(pcm.len() * 2);
    for &s in pcm {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    let b64 = BASE64_STANDARD.encode(&bytes);
    json!({
        "type": "audio",
        "session_id": session_id,
        "sequence": sequence,
        "pcm_base64": b64,
    })
    .to_string()
}

#[cfg(test)]
#[test]
#[ignore = "manual paired release benchmark"]
fn perf_module_two_sherpa_audio_frames() {
    let pcm: Vec<i16> = (0..1_280).map(|i| (i * 193 - 29_000) as i16).collect();
    let mut encoder = SherpaAudioFrame::new("fixture\"中\\雪");
    crate::perf::measure("sherpa-frames-1000", 8, || {
        for sequence in 0..1_000 {
            let frame = encoder.encode(sequence, std::hint::black_box(&pcm));
            std::hint::black_box(frame);
        }
    });
}

#[cfg(test)]
#[test]
fn sherpa_audio_encoder_matches_original_json_and_reuses_scratch() {
    let session = "quote\"/\\\r\n\t中文😀\0";
    let mut encoder = SherpaAudioFrame::new(session);
    for (sequence, pcm) in [
        (0, &[i16::MIN, -257, 0, 257, i16::MAX][..]),
        (u64::MAX, &[256, -1]),
        (2, &SHERPA_TAIL_SILENCE[..]),
        (3, &[0]),
    ] {
        assert_eq!(
            encoder.encode(sequence, pcm),
            encode_audio_frame_reference(session, sequence, pcm)
        );
    }
    let pcm_capacity = encoder.pcm_bytes.capacity();
    let text_capacity = encoder.text.capacity();
    encoder.encode(4, &SHERPA_TAIL_SILENCE);
    assert_eq!(encoder.pcm_bytes.capacity(), pcm_capacity);
    assert_eq!(encoder.text.capacity(), text_capacity);
}

/// Active real-time WebSocket streaming session connected to `talk-local-asr-sherpa.exe`.
pub struct SherpaStreamSession {
    ws: WebSocket<TcpStream>,
    session_id: String,
    pub model_id: String,
    sequence: u64,
    audio_frame: SherpaAudioFrame,
    latest_partial: String,
}

impl SherpaStreamSession {
    pub fn connect(port: u16, session_id: &str, model_id: &str) -> Result<Self, String> {
        let tcp = connect_sherpa_tcp(port, Duration::from_secs(2))
            .map_err(|e| format!("sherpa_tcp_connect_failed: {e}"))?;
        Self::start_websocket(tcp, port, session_id, model_id)
    }

    fn start_websocket(
        tcp: TcpStream,
        port: u16,
        session_id: &str,
        model_id: &str,
    ) -> Result<Self, String> {
        let _ = tcp.set_nodelay(true);
        let _ = tcp.set_read_timeout(Some(Duration::from_secs(4)));
        let _ = tcp.set_write_timeout(Some(Duration::from_secs(4)));

        let url = format!("ws://127.0.0.1:{port}/");
        let (mut ws, _) = tungstenite::client(&url, tcp)
            .map_err(|e| format!("sherpa_ws_handshake_failed: {e}"))?;

        let start_frame = json!({
            "type": "start",
            "session_id": session_id,
            "sample_rate_hz": TARGET_ASR_SAMPLE_RATE_HZ,
            "channels": 1,
        });
        ws.send(Message::Text(start_frame.to_string().into()))
            .map_err(|e| format!("sherpa_send_start_failed: {e}"))?;

        // Wait for `ready`
        loop {
            let msg = ws
                .read()
                .map_err(|e| format!("sherpa_wait_ready_failed: {e}"))?;
            if let Message::Text(txt) = msg {
                let parsed: SherpaServerMsg = serde_json::from_str(txt.as_str())
                    .map_err(|e| format!("sherpa_invalid_ready_json: {e}"))?;
                match parsed {
                    SherpaServerMsg::Ready { .. } => break,
                    SherpaServerMsg::Error { message } => {
                        return Err(format!("sherpa_start_error: {message}"));
                    }
                    _ => {}
                }
            }
        }

        // Switch underlying TcpStream to non-blocking during live audio streaming so pushing
        // 20ms-80ms mic chunks never blocks the capture/VAD loop!
        let _ = ws.get_ref().set_nonblocking(true);

        Ok(Self {
            ws,
            session_id: session_id.to_string(),
            model_id: model_id.to_string(),
            sequence: 0,
            audio_frame: SherpaAudioFrame::new(session_id),
            latest_partial: String::new(),
        })
    }

    pub fn push_pcm16(&mut self, pcm: &[i16]) -> Result<Option<String>, String> {
        if pcm.is_empty() {
            return Ok(None);
        }
        let frame = self.audio_frame.encode(self.sequence, pcm);
        self.sequence += 1;

        let _ = self.ws.get_ref().set_nonblocking(false);
        // Tungstenite owns its message; the encoding scratch stays with the session.
        let sent = self.ws.send(Message::Text(frame.into()));
        let _ = self.ws.get_ref().set_nonblocking(true);
        sent.map_err(|e| format!("sherpa_send_audio_failed: {e}"))?;

        let mut updated: Option<String> = None;
        loop {
            match self.ws.read() {
                Ok(Message::Text(txt)) => {
                    if let Ok(parsed) = serde_json::from_str::<SherpaServerMsg>(txt.as_str()) {
                        match parsed {
                            SherpaServerMsg::Partial { text } | SherpaServerMsg::Final { text } => {
                                let trimmed = text.trim().to_string();
                                if !trimmed.is_empty() && trimmed != self.latest_partial {
                                    self.latest_partial = trimmed.clone();
                                    updated = Some(trimmed);
                                }
                            }
                            SherpaServerMsg::Error { message } => {
                                return Err(format!("sherpa_stream_error: {message}"));
                            }
                            _ => {}
                        }
                    }
                }
                Ok(Message::Ping(p)) => {
                    let _ = self.ws.get_ref().set_nonblocking(false);
                    let _ = self.ws.send(Message::Pong(p));
                    let _ = self.ws.get_ref().set_nonblocking(true);
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(ref io_err))
                    if io_err.kind() == std::io::ErrorKind::WouldBlock
                        || io_err.kind() == std::io::ErrorKind::TimedOut =>
                {
                    break;
                }
                Err(e) => return Err(format!("sherpa_poll_partial_failed: {e}")),
            }
        }
        Ok(updated)
    }

    pub fn latest_partial(&self) -> &str {
        &self.latest_partial
    }

    pub fn finish(self) -> Result<String, String> {
        self.finish_inner(false)
    }

    fn finish_inner(mut self, require_final: bool) -> Result<String, String> {
        // Push 360ms of right-context silence (5760 samples @ 16kHz) so streaming Zipformer
        // flushes final syllables and sentence-ending punctuation cleanly!
        let tail = self.push_pcm16(&SHERPA_TAIL_SILENCE);
        if require_final {
            tail?;
        }

        let _ = self.ws.get_ref().set_nonblocking(false);
        let _ = self
            .ws
            .get_ref()
            .set_read_timeout(Some(Duration::from_secs(5)));

        let stop_frame = json!({
            "type": "stop",
            "session_id": self.session_id,
        });
        self.ws
            .send(Message::Text(stop_frame.to_string().into()))
            .map_err(|e| format!("sherpa_send_stop_failed: {e}"))?;

        let mut final_text = self.latest_partial.clone();
        loop {
            match self.ws.read() {
                Ok(Message::Text(txt)) => {
                    let parsed: SherpaServerMsg = serde_json::from_str(txt.as_str())
                        .map_err(|e| format!("sherpa_final_json_error: {e}"))?;
                    match parsed {
                        SherpaServerMsg::Partial { text } => {
                            if !text.trim().is_empty() {
                                final_text = text.trim().to_string();
                            }
                        }
                        SherpaServerMsg::Final { text } => {
                            let t = text.trim().to_string();
                            if !t.is_empty() {
                                final_text = t;
                            }
                            let _ = self.ws.close(None);
                            return Ok(final_text);
                        }
                        SherpaServerMsg::Error { message } => {
                            return Err(format!("sherpa_final_error: {message}"));
                        }
                        SherpaServerMsg::Canceled {} if require_final => {
                            return Err("sherpa_warmup_missing_final".into())
                        }
                        SherpaServerMsg::Canceled {} => return Ok(final_text),
                        SherpaServerMsg::Ready { .. } => {}
                    }
                }
                Ok(Message::Close(_)) if require_final => {
                    return Err("sherpa_warmup_missing_final".into())
                }
                Ok(Message::Close(_)) => return Ok(final_text),
                Ok(_) => {}
                Err(e) => {
                    if !require_final && !final_text.is_empty() {
                        return Ok(final_text);
                    }
                    return Err(format!("sherpa_wait_final_failed: {e}"));
                }
            }
        }
    }

    pub fn cancel(mut self) {
        let _ = self.ws.get_ref().set_nonblocking(false);
        let cancel_frame = json!({
            "type": "cancel",
            "session_id": self.session_id,
        });
        let _ = self.ws.send(Message::Text(cancel_frame.to_string().into()));
        let _ = self.ws.close(None);
    }
}

/// Transcribes `16kHz` mono `i16` PCM against an OpenAI-compatible Cloud STT endpoint.
/// Supports both `/audio/transcriptions` multipart upload and `/chat/completions` `input_audio`
/// (ported from `Neuro\Talk\crates\talk-client\src\lib.rs`).
pub(crate) fn cloud_voice_agent(provider: &str) -> &'static ureq::Agent {
    static AUTO: OnceLock<ureq::Agent> = OnceLock::new();
    static CLOUD: OnceLock<ureq::Agent> = OnceLock::new();
    let (pool, connect_ms, write_secs, read_secs) = if provider.trim().eq_ignore_ascii_case("cloud")
    {
        (&CLOUD, 4_000, 12, 20)
    } else {
        (&AUTO, 650, 10, 18)
    };
    pool.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_millis(connect_ms))
            .timeout_write(Duration::from_secs(write_secs))
            .timeout_read(Duration::from_secs(read_secs))
            .build()
    })
}

#[cfg(test)]
#[test]
fn cloud_voice_agents_are_shared_by_policy() {
    let auto = cloud_voice_agent("auto");
    let cloud = cloud_voice_agent(" CLOUD ");
    assert!(std::ptr::eq(auto, cloud_voice_agent("fallback")));
    assert!(std::ptr::eq(cloud, cloud_voice_agent("cloud")));
    assert!(!std::ptr::eq(auto, cloud));
}

pub fn transcribe_cloud_openai(
    cfg: &AsrConfig,
    pcm_16k: &[i16],
) -> Result<(String, String), String> {
    let base = cfg.cloud_base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("cloud_stt_base_url_empty".to_string());
    }
    let wav_bytes = encode_mono_16khz_wav(pcm_16k);
    let model = if cfg.cloud_model.trim().is_empty() {
        "whisper-1"
    } else {
        cfg.cloud_model.trim()
    };

    if cfg.cloud_api_style == "chat_completions_audio" || base.ends_with("/chat/completions") {
        let url = if base.ends_with("/chat/completions") {
            base.to_string()
        } else {
            format!("{base}/chat/completions")
        };
        let b64 = BASE64_STANDARD.encode(&wav_bytes);
        let body = json!({
            "model": model,
            "temperature": 0,
            "messages": [
                {
                    "role": "system",
                    "content": "Transcribe the user's spoken audio verbatim. Output ONLY the transcript text with natural punctuation and no commentary."
                },
                {
                    "role": "user",
                    "content": [
                        {
                            "type": "input_audio",
                            "input_audio": {
                                "data": b64,
                                "format": "wav"
                            }
                        }
                    ]
                }
            ]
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
            .map_err(|e| format!("cloud_chat_audio_stt_failed: {e}"))?;
        let mut raw = String::new();
        resp.into_reader()
            .take(1 << 20)
            .read_to_string(&mut raw)
            .map_err(|e| format!("cloud_stt_read_failed: {e}"))?;
        let parsed: Value =
            serde_json::from_str(&raw).map_err(|e| format!("cloud_stt_json_failed: {e}"))?;
        let txt = parsed["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_string();
        if txt.is_empty() {
            return Err("cloud_chat_audio_stt_empty".to_string());
        }
        return Ok((txt, format!("cloud-chat-audio/{model}")));
    }

    // Standard OpenAI `/audio/transcriptions` multipart/form-data
    let url = if base.ends_with("/audio/transcriptions") {
        base.to_string()
    } else {
        format!("{base}/audio/transcriptions")
    };
    let boundary = format!(
        "----MotVoiceBoundary{:016x}",
        crate::audio_io::now_epoch_ms()
    );
    let mut mp = Vec::with_capacity(wav_bytes.len() + 512);
    let append_field = |buf: &mut Vec<u8>, name: &str, val: &str| {
        buf.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        buf.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n{val}\r\n").as_bytes(),
        );
    };
    append_field(&mut mp, "model", model);
    append_field(&mut mp, "response_format", "json");
    if !cfg.language.trim().is_empty() && cfg.language.trim() != "auto" {
        append_field(&mut mp, "language", cfg.language.trim());
    }
    mp.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    mp.extend_from_slice(
        b"Content-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\n",
    );
    mp.extend_from_slice(b"Content-Type: audio/wav\r\n\r\n");
    mp.extend_from_slice(&wav_bytes);
    mp.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let agent = cloud_voice_agent(&cfg.provider);
    let mut req = agent.post(&url).set(
        "Content-Type",
        &format!("multipart/form-data; boundary={boundary}"),
    );
    if !cfg.cloud_api_key.trim().is_empty() {
        req = req.set(
            "Authorization",
            &format!("Bearer {}", cfg.cloud_api_key.trim()),
        );
    }
    let resp = req
        .send_bytes(&mp)
        .map_err(|e| format!("cloud_audio_transcriptions_failed: {e}"))?;
    let mut raw = String::new();
    resp.into_reader()
        .take(1 << 20)
        .read_to_string(&mut raw)
        .map_err(|e| format!("cloud_stt_read_failed: {e}"))?;
    let parsed: Value =
        serde_json::from_str(&raw).map_err(|e| format!("cloud_stt_json_failed: {e}"))?;
    let txt = parsed["text"].as_str().unwrap_or("").trim().to_string();
    if txt.is_empty() {
        return Err("cloud_audio_transcriptions_empty".to_string());
    }
    Ok((txt, format!("cloud-openai/{model}")))
}

/// Zero-dependency Windows `System.Speech.Recognition` fallback if a machine has neither Cloud STT
/// nor `%LOCALAPPDATA%\Talk` Sherpa-ONNX models installed.
pub fn transcribe_windows_sapi_fallback(pcm_16k: &[i16]) -> Result<(String, String), String> {
    let wav_bytes = encode_mono_16khz_wav(pcm_16k);
    let tmp_path = std::env::temp_dir().join(format!(
        "mot_sapi_asr_{}.wav",
        crate::audio_io::now_epoch_ms()
    ));
    fs::write(&tmp_path, &wav_bytes).map_err(|e| format!("write_sapi_temp_wav_failed: {e}"))?;
    let escaped = tmp_path.to_string_lossy().replace('\'', "''");
    let script = format!(
        "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; \
         Add-Type -AssemblyName System.Speech; \
         $culture = [System.Globalization.CultureInfo]::GetCultureInfo('zh-CN'); \
         $rec = New-Object System.Speech.Recognition.SpeechRecognitionEngine($culture); \
         $rec.LoadGrammar((New-Object System.Speech.Recognition.DictationGrammar)); \
         $rec.SetInputToWaveFile('{escaped}'); \
         $res = $rec.Recognize(); \
         $rec.Dispose(); \
         if ($null -ne $res) {{ Write-Output $res.Text }}"
    );
    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        &script,
    ]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd.output();
    let _ = fs::remove_file(&tmp_path);
    let output = out.map_err(|e| format!("windows_sapi_spawn_failed: {e}"))?;
    let txt = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Ok((txt, "windows-sapi/zh-CN".to_string()))
}
