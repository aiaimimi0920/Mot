//! Plan A Dual-Source Speech Recognition (ASR):
//! 1. Cloud Configurable OpenAI-Compatible STT (`/audio/transcriptions` multipart OR `/chat/completions` `input_audio`),
//!    ported from `Neuro\Talk\crates\talk-client\src\lib.rs`.
//! 2. Local Zero-Config Real-Time Streaming Sherpa-ONNX Worker (`talk-local-asr-sherpa.exe` + `zipformer-zh-en-punct-int8-480ms`),
//!    auto-discovered from `%LOCALAPPDATA%\Talk` (or custom path) and supervised over loopback WebSocket,
//!    ported from `Neuro\Talk\crates\talk-client\src\streaming_asr.rs`.
//! 3. Windows `System.Speech.Recognition` fallback if neither Cloud STT nor Sherpa-ONNX exists.

use crate::audio_io::TARGET_ASR_SAMPLE_RATE_HZ;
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
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};
#[cfg(test)]
use tungstenite::{Message, WebSocket};

mod bundle;
mod cloud;
mod stream;
pub use bundle::{discover_local_sherpa_bundle, DiscoveredSherpaBundle};
pub(crate) use cloud::cloud_voice_agent;
pub use cloud::{transcribe_cloud_openai, transcribe_windows_sapi_fallback};
pub use stream::SherpaStreamSession;
#[cfg(test)]
use stream::SHERPA_TAIL_SILENCE;
use stream::{SHERPA_BATCH_CHUNK_SAMPLES, SHERPA_FRAME_SAMPLES};

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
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
    pub fn cloud_is_configured(&self) -> bool {
        !self.cloud_base_url.trim().is_empty()
    }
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
                    self.check_starting_child(endpoint)?;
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
        mut start: impl FnMut(Option<&str>, Option<&str>) -> Result<RunningSherpaChild, String>,
    ) -> Result<(SherpaStreamSession, SherpaEndpoint), String> {
        for attempt in 0..2 {
            let endpoint = self.ensure_endpoint(override_worker, override_model_dir, &mut start)?;
            match self.connect_endpoint(&endpoint, session_id) {
                Ok(stream) => return Ok((stream, endpoint)),
                Err(err) => {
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
                    if attempt == 1 || startup_expired {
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
    // In the Windows desktop PTT probe two inference threads finalized the
    // stream faster than four without changing the transcript or audio framing.
    let threads = std::thread::available_parallelism()
        .map(|n| n.get().min(2))
        .unwrap_or(2);
    #[cfg(test)]
    let threads = match std::env::var("MOT_PTT_PROBE_SHERPA_THREADS") {
        Ok(value) => value
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=4).contains(n))
            .expect("MOT_PTT_PROBE_SHERPA_THREADS must be in 1..=4"),
        Err(std::env::VarError::NotPresent) => threads,
        Err(err) => panic!("invalid MOT_PTT_PROBE_SHERPA_THREADS: {err}"),
    };
    #[cfg(test)]
    if std::env::var_os("MOT_PTT_PROBE_WAV_DIR").is_some() {
        println!("ptt_config sherpa_threads={threads}");
    }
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
    // Trace builds of the newer worker must match the installed worker's zero
    // internal padding. This never changes the production launch or Mot's tail.
    #[cfg(test)]
    if let Ok(value) = std::env::var("MOT_PTT_PROBE_WORKER_TAIL_MS") {
        let ms = value.parse::<u32>().expect("worker probe tail must be u32");
        assert!(ms <= 2000, "worker probe tail must be in 0..=2000");
        cmd.arg("--online-tail-padding-ms").arg(ms.to_string());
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
        startup_deadline: Some(Instant::now() + SHERPA_LISTEN_TIMEOUT),
        // Discovery can fall back if an explicit path is unavailable. Reusing the
        // result for an unchanged override avoids killing it for each utterance.
        requested_worker: override_path(override_worker).map(Path::to_path_buf),
        requested_model_dir: override_path(override_model_dir).map(Path::to_path_buf),
    })
}

fn connect_sherpa_tcp(port: u16, timeout: Duration) -> io::Result<TcpStream> {
    let endpoint = SocketAddr::from(([127, 0, 0, 1], port));
    let tcp = TcpStream::connect_timeout(&endpoint, timeout)?;
    // Windows can connect an ephemeral loopback socket to itself before the
    // worker binds. A WebSocket handshake would then read its own HTTP request.
    if tcp.local_addr()? == endpoint {
        return Err(io::Error::new(
            io::ErrorKind::ConnectionRefused,
            "sherpa_loopback_self_connection",
        ));
    }
    Ok(tcp)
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
            warm.send(Message::Text(
                r#"{"type":"error","message":"sherpa-online produced no final transcript"}"#.into(),
            ))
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

    #[test]
    fn exhausted_cold_listen_window_does_not_load_the_model_twice() {
        let supervisor = LocalSherpaSupervisor::new();
        let closed_port = allocate_ephemeral_port().unwrap();
        let mut starts = 0;
        let result = supervisor.open_stream_recovering(None, None, "cold", |_, _| {
            starts += 1;
            Ok(fixture_worker(
                closed_port,
                Some(Instant::now() - Duration::from_millis(1)),
            ))
        });
        assert_eq!(result.err().unwrap(), "sherpa_worker_listen_timeout");
        assert_eq!(starts, 1);
        assert!(supervisor.inner.lock().unwrap().is_none());
    }

    #[test]
    fn stale_cold_endpoint_error_cannot_kill_a_worker_that_became_ready() {
        let supervisor = LocalSherpaSupervisor::new();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let recover = std::thread::scope(|scope| {
            let (send_pid, receive_pid) = std::sync::mpsc::channel();
            let (cold_started, wait_for_cold) = std::sync::mpsc::channel();
            let server = scope.spawn(move || {
                let mut cold = accept_ws(&listener);
                assert_eq!(read_json(&mut cold)["session_id"], "cold");
                cold_started.send(()).unwrap();
                let mut foreground = accept_ws(&listener);
                assert_eq!(read_json(&mut foreground)["session_id"], "foreground");
                foreground
                    .send(Message::Text(r#"{"type":"ready"}"#.into()))
                    .unwrap();
                let foreground_pid = receive_pid.recv_timeout(Duration::from_secs(3)).unwrap();
                cold.send(Message::Text(
                    r#"{"type":"error","message":"fixture rejected first session"}"#.into(),
                ))
                .unwrap();
                let mut retried = accept_ws(&listener);
                assert_eq!(read_json(&mut retried)["session_id"], "cold");
                retried
                    .send(Message::Text(r#"{"type":"ready"}"#.into()))
                    .unwrap();
                foreground_pid
            });
            let cold = scope.spawn(|| {
                supervisor.open_stream_recovering(None, None, "cold", |_, _| {
                    Ok(fixture_worker(
                        port,
                        Some(Instant::now() + Duration::from_secs(5)),
                    ))
                })
            });
            wait_for_cold.recv_timeout(Duration::from_secs(3)).unwrap();
            let foreground = supervisor
                .open_stream_recovering(None, None, "foreground", |_, _| {
                    panic!("foreground must reuse the starting worker")
                })
                .unwrap();
            send_pid.send(foreground.1.pid).unwrap();
            let cold = cold.join().unwrap().unwrap();
            assert_eq!(cold.1.pid, server.join().unwrap());
            cold
        });
        assert_eq!(recover.1.port, port);
    }
}
