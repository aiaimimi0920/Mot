//! Keep the initial boot report separate from recovery and live readiness.
//! Never send filesystem paths, server messages or raw I/O errors to clients.
use super::{Arc, Instant, Ordering, VoiceEngine};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub(super) struct BootReport {
    elapsed_ms: u64,
    failure: Option<&'static str>,
}

fn category(error: &str) -> &'static str {
    match error.split(':').next().unwrap_or_default() {
        "sherpa_worker_listen_timeout" => "listen_timeout",
        "sherpa_worker_exited_during_startup" => "worker_exited",
        "sherpa_ws_handshake_failed" | "sherpa_tcp_connect_failed" => "connection",
        "sherpa_start_error" | "sherpa_wait_ready_failed" | "sherpa_invalid_ready_json" => "start",
        "sherpa_final_error"
        | "sherpa_wait_final_failed"
        | "sherpa_missing_final"
        | "sherpa_warmup_missing_final"
        | "sherpa_final_json_error" => "inference",
        code if code.starts_with("sherpa_peer_") => "peer_verification",
        _ => "unavailable",
    }
}

impl VoiceEngine {
    pub(super) fn start_sherpa_warmup(self: &Arc<Self>, started: Instant) -> Result<(), String> {
        // A canceled press may be followed immediately by another one. Keep
        // a single warm-up in flight and never retain the triggering audio.
        if self.sherpa_booting.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        let engine = Arc::clone(self);
        let initial = self.sherpa_warmup.get().is_none();
        std::thread::Builder::new()
            .name("mot-voiced-warm-asr".to_string())
            .spawn(move || {
                let asr = engine.current_config().asr;
                let result = engine.sherpa.warm_up_inference(
                    asr.sherpa_worker_path.as_deref(),
                    asr.sherpa_model_dir.as_deref(),
                );
                let failure = result.as_ref().err().map(|e| category(e));
                let elapsed_ms = started.elapsed().as_millis() as u64;
                if initial {
                    engine.sherpa_warmup.set(BootReport { elapsed_ms, failure })
                        .expect("one Sherpa boot report per voice engine");
                }
                engine.sherpa_booting.store(false, Ordering::Release);
                if let Ok((port, bundle)) = result {
                    eprintln!("[mot-voiced] local Sherpa-ONNX warm on 127.0.0.1:{port} model={}", bundle.model_id);
                } else if let Some(reason) = failure {
                    eprintln!("[mot-voiced] local Sherpa-ONNX warm-up failed ({reason}) after {elapsed_ms}ms");
                }
            })
            .map_err(|e| {
                self.sherpa_booting.store(false, Ordering::Release);
                format!("sherpa_warmup_thread_failed: {e}")
            })?;
        Ok(())
    }
}

#[test]
fn boot_diagnostics_are_redacted_and_cannot_grant_readiness() {
    use super::{mpsc, VoiceServiceConfig};
    use serde_json::json;
    for (error, expected) in [
        ("sherpa_worker_listen_timeout", "listen_timeout"),
        ("sherpa_start_error: private detail", "start"),
        ("sherpa_peer_lookup_failed: 5", "peer_verification"),
        ("private worker error", "unavailable"),
    ] {
        assert_eq!(category(error), expected);
    }
    let (tx, _rx) = mpsc::channel();
    let engine = VoiceEngine::unstarted(None, VoiceServiceConfig::default(), tx);
    engine
        .sherpa_warmup
        .set(BootReport {
            elapsed_ms: 100,
            failure: None,
        })
        .unwrap();
    let status = engine.status_json(u64::MAX);
    assert_eq!(
        status["sherpa_warmup"],
        json!({"elapsed_ms":100,"failure":null})
    );
    assert_eq!(status["sherpa_ready"], false);
}
