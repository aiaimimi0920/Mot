//! Revoke microphone access on the control thread, not behind a slow ASR request.
use super::*;
use std::sync::atomic::AtomicU64;

#[derive(Default)]
pub(super) struct Microphone {
    handle: Mutex<Option<ContinuousMicHandle>>,
    epoch: AtomicU64,
    vad_epoch: Arc<AtomicU64>,
    vad_valid_after_seq: AtomicU64,
}

impl VoiceEngine {
    pub(super) fn mic_epoch(&self) -> u64 {
        self.mic.epoch.load(Ordering::Acquire)
    }

    pub(super) fn vad_epoch(&self) -> u64 {
        self.mic.vad_epoch.load(Ordering::Acquire)
    }

    pub(super) fn vad_valid_after_seq(&self) -> u64 {
        self.mic.vad_valid_after_seq.load(Ordering::Acquire)
    }

    // Called with the config write lock held, so no old final can race publication.
    pub(super) fn apply_mic_permissions(
        &self,
        before: &VadConfig,
        after: &VadConfig,
        invalidate_audio: bool,
    ) {
        if !before.voice_input_enabled && after.voice_input_enabled {
            self.telemetry
                .lock()
                .expect("telemetry lock poisoned")
                .mic_input_error = None;
        }
        // A new scene or a new recognizer in the same mode invalidates queued
        // audio, the callback assembler and pre-roll without reopening hardware.
        if invalidate_audio
            || before.hands_free_enabled != after.hands_free_enabled
            || before.voice_input_enabled != after.voice_input_enabled
        {
            // Preserve event history for diagnostics. A delayed poll must not
            // replay actions from the previous grant, even after re-enabling.
            let last = self.events.lock().expect("voice event lock poisoned").0;
            self.mic.vad_valid_after_seq.store(last, Ordering::Release);
            self.mic.vad_epoch.fetch_add(1, Ordering::AcqRel);
        }
        if before.hands_free_enabled && (invalidate_audio || !after.hands_free_enabled) {
            let mut telemetry = self.telemetry.lock().expect("telemetry lock poisoned");
            if telemetry.capture_mode == "hands_free_vad" {
                telemetry.capture_mode = "none".into();
                telemetry.capturing = false;
                telemetry.partial_text.clear();
            }
        }
        if before.voice_input_enabled && !after.voice_input_enabled {
            self.mic.epoch.fetch_add(1, Ordering::AcqRel);
            self.mic.handle.lock().expect("mic lock poisoned").take();
            let mut telemetry = self.telemetry.lock().expect("telemetry lock poisoned");
            telemetry.mic_hw_active = false;
            telemetry.mic_peak = 0.0;
            telemetry.mic_rms = 0.0;
            telemetry.capturing = false;
            telemetry.capture_mode = "none".into();
            telemetry.partial_text.clear();
        }
    }

    pub(super) fn ensure_microphone(self: &Arc<Self>, epoch: u64) -> Result<(), String> {
        if self.mic_epoch() != epoch || self.mic.handle.lock().expect("mic lock poisoned").is_some()
        {
            return Ok(());
        }
        let pipe = self.pipeline_tx.clone();
        let engine = Arc::downgrade(self);
        let handle = ContinuousMicHandle::start_scoped(
            Arc::clone(&self.mic.vad_epoch),
            move |vad_epoch, frame| {
                pipe.send(PipelineMsg::MicFrame {
                    mic_epoch: epoch,
                    vad_epoch,
                    frame,
                })
                .is_ok()
            },
            move || {
                // Runs on the host after dropping the stream, not in the audio callback.
                if let Some(engine) = engine.upgrade() {
                    engine.input_failed(epoch, "mic_stream_interrupted");
                }
            },
        )?;
        let mut slot = self.mic.handle.lock().expect("mic lock poisoned");
        if self.mic_epoch() != epoch {
            // Permission was revoked during hardware initialization. Drop stops the host.
            return Ok(());
        }
        let mut telemetry = self.telemetry.lock().expect("telemetry lock poisoned");
        telemetry.mic_hw_active = true;
        telemetry.mic_device_name = Some(handle.device_name.clone());
        *slot = Some(handle);
        Ok(())
    }

    pub(super) fn input_failed(&self, epoch: u64, reason: &'static str) {
        let _update = self
            .config_updates
            .lock()
            .expect("voice updates lock poisoned");
        let mut cfg = self.current_config();
        if epoch != self.mic_epoch() || !cfg.vad.voice_input_enabled {
            return;
        }
        cfg.vad.voice_input_enabled = false;
        cfg.vad.hands_free_enabled = false;
        if let Err(error) = self.publish_config(&cfg, false) {
            eprintln!("[mot-voiced] failed to notify pipeline of microphone loss: {error}");
        }
        self.telemetry
            .lock()
            .expect("telemetry lock poisoned")
            .mic_input_error = Some(reason);
        self.emit_event(VoiceEvent {
            seq: 0,
            timestamp_ms: 0,
            capture_id: None,
            kind: "error".into(),
            text: None,
            trigger_mode: Some("microphone".into()),
            engine: None,
            barge_in: false,
            latency_ms: None,
            detail: Some(reason.into()),
        });
    }

    pub(super) fn finalize_vad(
        self: &Arc<Self>,
        cap: ActiveUtteranceCapture,
        cfg: &AsrConfig,
        started: Instant,
    ) {
        let epoch = cap.vad_epoch;
        if epoch != self.vad_epoch() {
            cap.cancel();
            self.clear_capture_telemetry();
            return;
        }
        let result = cap.finalize(self, cfg);
        self.settle_vad(epoch, result, started);
    }

    fn settle_vad(
        &self,
        epoch: u64,
        result: Result<(String, String, bool), String>,
        started: Instant,
    ) {
        let guard = self.config.read().expect("voice config lock poisoned");
        if epoch != self.vad_epoch() || !CaptureKind::HandsFreeVad.allowed(&guard.vad) {
            self.clear_capture_telemetry();
            return;
        }
        match result {
            Ok((txt, eng, barged)) => {
                self.commit_final_utterance(
                    &txt,
                    "hands_free_vad",
                    &eng,
                    barged,
                    started.elapsed().as_millis() as u64,
                    None,
                );
            }
            Err(_) => {
                self.clear_capture_telemetry();
                self.emit_event(VoiceEvent {
                    seq: 0,
                    timestamp_ms: 0,
                    capture_id: None,
                    kind: "error".into(),
                    text: None,
                    trigger_mode: Some("hands_free_vad".into()),
                    engine: None,
                    barge_in: false,
                    latency_ms: None,
                    detail: Some("vad_finalize_failed".into()),
                });
            }
        }
    }
}

#[cfg(test)]
#[test]
fn device_failure_retires_ptt_and_vad_and_cannot_revoke_a_replacement() {
    let (tx, _rx) = mpsc::channel();
    let mut cfg = VoiceServiceConfig::default();
    cfg.vad.voice_input_enabled = true;
    cfg.vad.hands_free_enabled = true;
    let engine = VoiceEngine::unstarted(None, cfg, tx);
    let mic = engine.mic_epoch();
    let vad = engine.vad_epoch();
    engine.start_capture("lost").unwrap();
    let old = engine.ptt.lock().unwrap().clone().unwrap();
    engine.input_failed(mic, "mic_stream_interrupted");
    let status = engine.status_json(0);
    assert_eq!(status["interaction_mode"], "off");
    assert_eq!(status["mic_input_error"], "mic_stream_interrupted");
    assert_eq!(status["mic_hw_active"], false);
    assert_eq!(status["events"][0]["kind"], "error");
    assert!(engine.start_capture("blocked").is_err());
    engine.update_mode(&json!({"mode":"dual"})).unwrap();
    engine.input_failed(mic, "mic_open_failed");
    engine.start_capture("fresh").unwrap();
    let result = || Ok(("断开的录音".into(), "fixture".into(), false));
    engine.settle_vad(vad, result(), Instant::now());
    let reply = engine.settle_ptt(&old, Instant::now(), result()).unwrap();
    assert_eq!(reply["canceled"], true);
    let status = engine.status_json(0);
    assert_eq!(status["interaction_mode"], "dual_active");
    assert_eq!(status["total_utterances"], 0);
    assert!(status["mic_input_error"].is_null());
    assert_eq!(engine.ptt.lock().unwrap().as_deref(), Some("fresh"));
}

#[cfg(test)]
#[test]
fn scene_reset_drops_old_audio_without_reauthorizing_or_reopening_the_device() {
    let (tx, rx) = mpsc::channel();
    let engine = Arc::new(VoiceEngine::unstarted(
        None,
        VoiceServiceConfig::default(),
        tx,
    ));
    *engine.status_probe.lock().unwrap() = Some(StatusProbe::fixture("virtual"));
    let mut poll = ControllerPoll::new(&engine);
    let id = poll.renew().unwrap();
    engine.reset_scene_input(id).unwrap();
    assert!(!engine.current_config().vad.voice_input_enabled);
    engine
        .mode_from(&json!({"mode":"dual"}), InputClient::Remote(Some(id)))
        .unwrap();
    let mic = engine.mic_epoch();
    let vad = engine.vad_epoch();
    let result = |text: &str| Ok((text.into(), "fixture".into(), false));
    engine.settle_vad(vad, result("上个场景"), Instant::now());
    let last = engine.events.lock().unwrap().0;
    engine.start_capture("same-id").unwrap();
    let old = engine.ptt.lock().unwrap().clone().unwrap();
    assert_eq!(
        engine.reset_scene_input(id + 1).unwrap_err(),
        "voice_controller_changed"
    );
    assert!(engine.ptt_is_current(&old));
    assert_eq!(engine.vad_epoch(), vad);
    let _ = rx.try_iter().count();
    let reply = engine.reset_scene_input(id).unwrap();
    assert_eq!(reply["controller_epoch"], id);
    assert_eq!(reply["vad_valid_after_seq"], last);
    assert_eq!(engine.mic_epoch(), mic);
    assert_ne!(engine.vad_epoch(), vad);
    assert!(engine.current_config().vad.hands_free_enabled);
    assert!(matches!(rx.try_recv(), Ok(PipelineMsg::PttCancel)));
    assert!(matches!(rx.try_recv(), Ok(PipelineMsg::SyncMicActivation)));
    engine.start_capture("same-id").unwrap();
    let stale = engine
        .settle_ptt(&old, Instant::now(), result("旧按键"))
        .unwrap();
    assert_eq!(stale["canceled"], true);
    engine.cancel_capture("same-id").unwrap();
    engine.settle_vad(vad, result("旧自由麦"), Instant::now());
    engine.settle_vad(engine.vad_epoch(), result("新自由麦"), Instant::now());
    let t = engine.telemetry.lock().unwrap();
    assert_eq!(t.total_utterances, 2);
    assert_eq!(t.last_final_text, "新自由麦");
}

#[cfg(test)]
#[test]
fn revocation_rejects_late_vad_and_discards_frames_even_after_reenable() {
    let (tx, _rx) = mpsc::channel();
    let mut cfg = VoiceServiceConfig::default();
    cfg.vad.voice_input_enabled = true;
    cfg.vad.hands_free_enabled = true;
    let engine = VoiceEngine::unstarted(None, cfg, tx);
    let old_mic = engine.mic_epoch();
    let old_vad = engine.vad_epoch();
    engine.settle_vad(
        old_vad,
        Ok(("先前已提交".into(), "fixture".into(), false)),
        Instant::now(),
    );
    let first_event = engine.status_json(0)["latest_seq"].as_u64().unwrap();
    assert!(first_event > 0);
    let result = || Ok(("旧指令".into(), "fixture".into(), false));
    engine.update_mode(&json!({"mode":"ptt"})).unwrap();
    assert_eq!(engine.mic_epoch(), old_mic);
    let rearm = engine.update_mode(&json!({"mode":"dual"})).unwrap();
    assert!(rearm["vad_valid_after_seq"].as_u64().unwrap() >= first_event);
    engine.settle_vad(old_vad, result(), Instant::now());
    let active = engine.vad_epoch();
    engine.update_mode(&json!({"mode":"off"})).unwrap();
    engine.update_mode(&json!({"mode":"dual"})).unwrap();
    assert_ne!(engine.mic_epoch(), old_mic);
    engine.settle_vad(active, result(), Instant::now());
    assert_eq!(engine.telemetry.lock().unwrap().total_utterances, 1);
    engine.settle_vad(
        engine.vad_epoch(),
        Ok(("新指令".into(), "fixture".into(), false)),
        Instant::now(),
    );
    assert_eq!(engine.telemetry.lock().unwrap().last_final_text, "新指令");
    let report = engine.status_json(0);
    let fence = report["vad_valid_after_seq"].as_u64().unwrap();
    let mut finals = report["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "asr_final");
    assert!(finals.next().unwrap()["seq"].as_u64().unwrap() <= fence);
    assert!(finals.next().unwrap()["seq"].as_u64().unwrap() > fence);
    assert!(finals.next().is_none());
}
