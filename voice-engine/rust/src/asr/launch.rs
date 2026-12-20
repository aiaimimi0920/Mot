use super::{bundle, pinned, RunningSherpaChild, SHERPA_LISTEN_TIMEOUT};
use crate::audio_io::TARGET_ASR_SAMPLE_RATE_HZ;
use std::io;
use std::net::{SocketAddr, TcpListener, TcpStream};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
#[cfg(windows)]
pub(super) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub(super) fn connect_sherpa_tcp(port: u16, timeout: Duration) -> io::Result<TcpStream> {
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

pub(super) fn allocate_ephemeral_port() -> Result<u16, String> {
    let listener =
        TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind_ephemeral_port_failed: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("local_addr_failed: {e}"))?
        .port();
    drop(listener);
    Ok(port)
}

pub(super) fn start_sherpa_worker(
    override_worker: Option<&str>,
    override_model_dir: Option<&str>,
) -> Result<RunningSherpaChild, String> {
    let bundle = bundle::resolve(override_worker, override_model_dir)?;
    let verified = std::env::var_os(pinned::KEY)
        .map(|_| pinned::verify(&bundle.model_dir))
        .transpose()?;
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
        if let Some(hint) = std::env::var_os("MOT_PTT_PROBE_MODEL_TYPE") {
            assert_eq!(hint, "zipformer2");
            cmd.arg("--online-model-type").arg(hint);
            println!("ptt_model_type=zipformer2");
        } else {
            println!("ptt_model_type=auto");
        }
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
        requested_worker: override_worker.map(PathBuf::from),
        requested_model_dir: override_model_dir.map(PathBuf::from),
        verified,
        ready: Default::default(),
    })
}
