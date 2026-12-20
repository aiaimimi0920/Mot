//! Core real-time Voice Mode orchestrator supporting:
//! - Plan A Dual-Source ASR & TTS (Cloud OpenAI-compatible + Local Zero-Config Sherpa-ONNX & Warm Windows TTS)
//! - Simultaneous Dual-Active In-Game Mic Modes:
//!   1. Push-to-Talk (`按住说话`, key `V` or HUD button)
//!   2. Hands-Free Auto-VAD (`自由麦自动收音`) with generation-based Barge-In and Echo Guard.

use crate::asr::{
    transcribe_cloud_openai, transcribe_windows_sapi_fallback, AsrConfig, LocalSherpaSupervisor,
};
use crate::audio_io::{
    compute_pcm16_peak_and_rms, decode_wav_to_mono_16khz_pcm16, now_epoch_ms,
    wav_duration_and_rate, CancelableSpeakerPlayer, ContinuousMicHandle, MicFrame20ms,
    MIC_FRAME_SAMPLES_16K,
};
use crate::segmenter::{
    echo_overlap_ratio, evaluate_segment_readiness, sanitize_for_speech,
    split_sanitized_tts_clauses, SegmentReadiness, SegmenterConfig,
};
use crate::tts::{TtsConfig, WarmLocalTtsEngine};
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

mod capture;
mod config;
mod controller;
pub(crate) use controller::{ControllerPoll, InputClient};
mod frames;
mod live_cloud;
mod microphone;
mod pipeline;
mod playback;
mod preferences;
mod ptt;
mod transcription;
use capture::{take_capture_of_kind, ActiveUtteranceCapture, CaptureKind};
#[cfg(test)]
mod ptt_probe;
#[cfg(test)]
mod ptt_ui_probe;
mod status_probe;
mod warmup;
use status_probe::StatusProbe;

const PRE_ROLL_FRAMES_20MS: usize = 16; // 320ms pre-roll so VAD onset never clips initial syllable
const EVENT_HISTORY_CAP: usize = 128;
const MAX_UTTERANCE_SAMPLES_16K: usize = 16_000 * 30; // 30s safety cap

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VadConfig {
    /// Whether continuous Hands-Free Auto-VAD listening is active alongside Push-to-Talk.
    /// Granted explicitly for this daemon session, never inherited from a previous launch.
    pub hands_free_enabled: bool,
    /// Master switch for microphone listening, including PTT.
    pub voice_input_enabled: bool,
    /// Normal RMS threshold `[0.005..0.25]` for Hands-Free speech onset when companion is silent.
    pub speech_rms_threshold: f32,
    /// Elevated RMS threshold `[0.02..0.45]` required to trigger Hands-Free Barge-In while TTS is playing.
    pub barge_in_rms_threshold: f32,
    /// Enable automatic interruption after sustained speech over companion TTS.
    pub barge_in_enabled: bool,
    /// Trailing silence (ms) after clause/soft speech to auto-commit in Hands-Free mode.
    pub silence_commit_ms: u64,
    /// Trailing silence (ms) after sentence-ending punctuation (`。！？.!?`) to auto-commit faster.
    pub punctuation_commit_ms: u64,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            hands_free_enabled: false,
            voice_input_enabled: false,
            speech_rms_threshold: 0.020,
            barge_in_rms_threshold: 0.062,
            barge_in_enabled: true,
            silence_commit_ms: 540,
            punctuation_commit_ms: 340,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VoiceServiceConfig {
    pub asr: AsrConfig,
    pub tts: TtsConfig,
    pub vad: VadConfig,
}

#[derive(Debug, Clone, Serialize)]
pub struct VoiceEvent {
    pub seq: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capture_id: Option<String>,
    pub timestamp_ms: u64,
    /// `"asr_partial"` | `"asr_final"` | `"barge_in"` | `"ptt_started"` | `"vad_started"`
    /// | `"tts_started"` | `"tts_finished"` | `"tts_interrupted"` | `"mode_changed"` | `"error"`
    pub kind: String,
    pub text: Option<String>,
    pub trigger_mode: Option<String>,
    pub engine: Option<String>,
    pub barge_in: bool,
    pub latency_ms: Option<u64>,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct LiveVoiceTelemetry {
    pub mic_hw_active: bool,
    pub mic_input_error: Option<&'static str>,
    pub mic_device_name: Option<String>,
    pub mic_peak: f32,
    pub mic_rms: f32,
    pub capturing: bool,
    /// `"none"` | `"push_to_talk"` | `"hands_free_vad"`
    pub capture_mode: String,
    pub partial_text: String,
    pub last_final_text: String,
    pub last_asr_engine: String,
    pub last_tts_text: String,
    pub last_tts_engine: String,
    pub last_tts_started_ms: u64,
    pub local_tts_ready: bool,
    pub local_tts_voice: Option<String>,
    pub total_utterances: u64,
    pub total_barge_ins: u64,
    pub total_tts_spoken: u64,
}

enum PipelineMsg {
    MicFrame {
        mic_epoch: u64,
        vad_epoch: u64,
        frame: MicFrame20ms,
    },
    PttStart {
        barged: bool,
        capture_id: Arc<str>,
    },
    PttStop {
        reply_tx: Sender<Result<Value, String>>,
        #[cfg(test)]
        enqueued: Instant,
    },
    PttCancel,
    InjectVadFrames {
        vad_epoch: u64,
        frames: Vec<MicFrame20ms>,
        force_barge_in: bool,
        reply_tx: Sender<Result<Value, String>>,
    },
    SyncMicActivation,
}

type SynthesizedClause = Result<(Vec<u8>, String), String>;

pub struct VoiceEngine {
    config_path: Option<PathBuf>,
    config_updates: Mutex<controller::State>,
    controller_wake: Condvar,
    ptt: Mutex<Option<Arc<str>>>,
    mic: microphone::Microphone,
    config: RwLock<VoiceServiceConfig>,
    status_probe: Arc<Mutex<Option<StatusProbe>>>,
    telemetry: Mutex<LiveVoiceTelemetry>,
    events: Mutex<(u64, VecDeque<VoiceEvent>)>,
    event_cv: Condvar,
    sherpa: Arc<LocalSherpaSupervisor>,
    // Admission hint only. Readiness is still established by worker inference.
    sherpa_booting: AtomicBool,
    sherpa_warmup: OnceLock<warmup::BootReport>,
    cloud_uploads: live_cloud::Uploads,
    local_tts: Arc<WarmLocalTtsEngine>,
    speaker: CancelableSpeakerPlayer,
    pipeline_tx: Sender<PipelineMsg>,
    shutdown: Arc<AtomicBool>,
}

impl VoiceEngine {
    pub fn new(config_path: Option<PathBuf>) -> Arc<Self> {
        Self::try_new(config_path).expect("voice initialization failed")
    }

    pub fn try_new(config_path: Option<PathBuf>) -> Result<Arc<Self>, String> {
        let initial_cfg = config::load(config_path.as_deref())?;

        let (pipeline_tx, pipeline_rx) = mpsc::channel::<PipelineMsg>();
        let engine = Arc::new(Self::unstarted(config_path, initial_cfg, pipeline_tx));
        let asr = engine.current_config().asr;
        let started = Instant::now();
        if asr.requires_sherpa() {
            // Validate explicit paths and the entire pinned bundle before any
            // pipeline, speaker or warm-up threads are started.
            engine.sherpa.ensure_started(
                asr.sherpa_worker_path.as_deref(),
                asr.sherpa_model_dir.as_deref(),
            )?;
        }

        engine.start_sherpa_warmup(started)?;

        let eng_warm_tts = Arc::clone(&engine);
        std::thread::Builder::new()
            .name("mot-voiced-warm-tts".to_string())
            .spawn(move || match eng_warm_tts.local_tts.warm_up() {
                Ok(voice) => {
                    eprintln!("[mot-voiced] local Windows TTS warm voice={voice}");
                    if let Ok(mut t) = eng_warm_tts.telemetry.lock() {
                        t.local_tts_ready = true;
                        t.local_tts_voice = Some(voice);
                    }
                }
                Err(e) => {
                    eprintln!("[mot-voiced] local Windows TTS warm-up warning: {e}");
                }
            })
            .ok();

        let eng_loop = Arc::clone(&engine);
        std::thread::Builder::new()
            .name("mot-voiced-pipeline".to_string())
            .spawn(move || {
                eng_loop.run_pipeline_loop(pipeline_rx);
            })
            .expect("spawn mot-voiced pipeline loop");

        Ok(engine)
    }

    fn unstarted(
        config_path: Option<PathBuf>,
        initial_cfg: VoiceServiceConfig,
        pipeline_tx: Sender<PipelineMsg>,
    ) -> Self {
        let speaker = CancelableSpeakerPlayer::new();
        speaker.set_muted(!initial_cfg.tts.enabled);
        Self {
            config_path,
            config_updates: Mutex::default(),
            controller_wake: Condvar::new(),
            ptt: Mutex::new(None),
            mic: microphone::Microphone::default(),
            config: RwLock::new(initial_cfg),
            status_probe: Arc::new(Mutex::new(None)),
            telemetry: Mutex::new(LiveVoiceTelemetry {
                capture_mode: "none".to_string(),
                ..Default::default()
            }),
            events: Mutex::new((0, VecDeque::with_capacity(EVENT_HISTORY_CAP))),
            event_cv: Condvar::new(),
            sherpa: Arc::new(LocalSherpaSupervisor::new()),
            sherpa_booting: AtomicBool::new(false),
            sherpa_warmup: OnceLock::new(),
            cloud_uploads: live_cloud::Uploads::default(),
            local_tts: Arc::new(WarmLocalTtsEngine::new()),
            speaker,
            pipeline_tx,
            shutdown: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn current_config(&self) -> VoiceServiceConfig {
        self.config
            .read()
            .expect("voice config lock poisoned")
            .clone()
    }

    pub fn emit_event(&self, mut ev: VoiceEvent) -> VoiceEvent {
        let mut guard = self
            .events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.0 += 1;
        ev.seq = guard.0;
        ev.timestamp_ms = now_epoch_ms();
        if guard.1.len() >= EVENT_HISTORY_CAP {
            guard.1.pop_front();
        }
        guard.1.push_back(ev.clone());
        #[cfg(test)]
        crate::perf::first_partial::emitted(&ev.kind, ev.trigger_mode.as_deref());
        drop(guard);
        self.event_cv.notify_all();
        ev
    }

    pub fn status_json(&self, since_seq: u64) -> Value {
        self.status_json_with_wait(since_seq, 0)
    }

    pub fn status_json_with_wait(&self, since_seq: u64, wait_ms: u64) -> Value {
        let (latest_seq, evs) = {
            let mut events = self
                .events
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if wait_ms > 0 && since_seq != u64::MAX {
                let deadline = Instant::now() + Duration::from_millis(wait_ms.min(1500));
                // A cursor ahead of the server means a restart, not an idle stream.
                while events.0 == since_seq {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        break;
                    }
                    (events, _) = self
                        .event_cv
                        .wait_timeout(events, remaining)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
            }
            let evs = events
                .1
                .iter()
                .filter(|e| e.seq > since_seq)
                .cloned()
                .collect::<Vec<_>>();
            (events.0, evs)
        };
        let (cfg, devices, sherpa_bundle) = self.status_probe_snapshot();
        let telem = self.telemetry.lock().map(|t| t.clone()).unwrap_or_default();

        let live = self.sherpa.live_status();
        let ready = live.as_ref().is_some_and(|(_, ready, _)| *ready);
        let verified = live.as_ref().is_some_and(|(_, _, pinned)| *pinned);
        let model = live
            .as_ref()
            .map(|(id, _, _)| id.as_str())
            .or_else(|| sherpa_bundle.as_ref().map(|b| b.model_id.as_str()));
        let active_asr_route = resolve_active_asr_label(&cfg.asr, model, ready);
        let active_tts_route = resolve_active_tts_label(&cfg.tts, &telem);
        let interaction_mode = if !cfg.vad.voice_input_enabled {
            "off"
        } else if cfg.vad.hands_free_enabled {
            "dual_active" // Both Hands-Free Auto-VAD + Push-to-Talk (V) active simultaneously!
        } else {
            "push_to_talk_only"
        };

        json!({
            "ok": true,
            "service": "mot-voiced",
            "interaction_mode": interaction_mode,
            "voice_input_enabled": cfg.vad.voice_input_enabled,
            "hands_free_enabled": cfg.vad.hands_free_enabled,
            "vad_valid_after_seq": self.vad_valid_after_seq(),
            "push_to_talk_enabled": cfg.vad.voice_input_enabled,
            "barge_in_enabled": cfg.vad.barge_in_enabled,
            "tts_enabled": cfg.tts.enabled,
            "tts_speaking": self.speaker.is_speaking(),
            "active_asr_route": active_asr_route,
            "active_tts_route": active_tts_route,
            "sherpa_discovered": sherpa_bundle.is_some(),
            "sherpa_ready": ready,
            "sherpa_warmup": self.sherpa_warmup.get(),
            "sherpa_verified_bundle": verified.then_some(crate::asr::SHERPA_BUNDLE_VERSION),
            "sherpa_model_id": model,
            "local_tts_ready": telem.local_tts_ready,
            "local_tts_voice": telem.local_tts_voice,
            "mic_hw_active": telem.mic_hw_active,
            "mic_input_error": telem.mic_input_error,
            "mic_device_name": telem.mic_device_name.or(devices.input_device_name.clone()),
            "mic_peak": telem.mic_peak,
            "mic_rms": telem.mic_rms,
            "capturing": telem.capturing,
            "capture_mode": telem.capture_mode,
            "partial_text": telem.partial_text,
            "last_final_text": telem.last_final_text,
            "last_asr_engine": telem.last_asr_engine,
            "last_tts_text": telem.last_tts_text,
            "last_tts_engine": telem.last_tts_engine,
            "total_utterances": telem.total_utterances,
            "total_barge_ins": telem.total_barge_ins,
            "total_tts_spoken": telem.total_tts_spoken,
            "devices": devices,
            "config": self.redacted_config_json(&cfg),
            "latest_seq": latest_seq,
            "events": evs,
        })
    }

    pub fn redacted_config_json(&self, cfg: &VoiceServiceConfig) -> Value {
        json!({
            "asr": {
                "provider": cfg.asr.provider,
                "cloud_base_url": cfg.asr.cloud_base_url,
                "cloud_has_key": !cfg.asr.cloud_api_key.trim().is_empty(),
                "cloud_model": cfg.asr.cloud_model,
                "cloud_api_style": cfg.asr.cloud_api_style,
                "language": cfg.asr.language,
                "sherpa_worker_path": cfg.asr.sherpa_worker_path,
                "sherpa_model_dir": cfg.asr.sherpa_model_dir,
            },
            "tts": {
                "provider": cfg.tts.provider,
                "enabled": cfg.tts.enabled,
                "cloud_base_url": cfg.tts.cloud_base_url,
                "cloud_has_key": !cfg.tts.cloud_api_key.trim().is_empty(),
                "cloud_model": cfg.tts.cloud_model,
                "cloud_voice": cfg.tts.cloud_voice,
                "speed": cfg.tts.speed,
                "local_rate": cfg.tts.local_rate,
                "local_voice_hint": cfg.tts.local_voice_hint,
            },
            "vad": cfg.vad,
        })
    }
}

#[cfg(test)]
#[test]
fn status_wait_skips_mismatched_cursors_wakes_on_events_and_times_out() {
    let (tx, _rx) = mpsc::channel();
    let engine = VoiceEngine::unstarted(None, VoiceServiceConfig::default(), tx);
    *engine.status_probe.lock().unwrap() = Some(StatusProbe::fixture("test"));
    let emit = || {
        engine.emit_event(VoiceEvent {
            seq: 0,
            timestamp_ms: 0,
            kind: "barge_in".into(),
            capture_id: None,
            text: None,
            trigger_mode: None,
            engine: None,
            barge_in: true,
            latency_ms: None,
            detail: None,
        })
    };
    emit();
    for (since_seq, count) in [(0, 1), (2, 0), (u64::MAX, 0)] {
        let start = Instant::now();
        let status = engine.status_json_with_wait(since_seq, 1000);
        assert!(start.elapsed() < Duration::from_millis(50));
        assert_eq!(status["latest_seq"], 1);
        assert_eq!(status["events"].as_array().unwrap().len(), count);
    }

    std::thread::scope(|scope| {
        let (ready, start) = mpsc::channel();
        let emit = &emit;
        let emitter = scope.spawn(move || {
            start.recv().unwrap();
            std::thread::sleep(Duration::from_millis(15));
            let emitted_at = Instant::now();
            emit();
            emitted_at
        });
        ready.send(()).unwrap();
        let status = engine.status_json_with_wait(1, 1000);
        let returned_at = Instant::now();
        assert!(returned_at - emitter.join().unwrap() < Duration::from_millis(50));
        assert_eq!(status["latest_seq"], 2);
        assert_eq!(status["events"][0]["kind"], "barge_in");
    });

    let start = Instant::now();
    let status = engine.status_json_with_wait(2, 25);
    assert!(start.elapsed() >= Duration::from_millis(25));
    assert_eq!(status["latest_seq"], 2);
    assert_eq!(status["events"], json!([]));
}

impl Drop for VoiceEngine {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        self.speaker.stop_immediately();
    }
}

fn resolve_active_asr_label(cfg: &AsrConfig, model: Option<&str>, ready: bool) -> String {
    if cfg.cloud_first() {
        format!("cloud-openai/{}", cfg.cloud_model)
    } else if let Some(model) = model.filter(|_| ready) {
        format!("local-sherpa/{model}")
    } else if model.is_some() || cfg.requires_sherpa() {
        "local-sherpa/not-ready".to_string()
    } else {
        "local-windows-sapi/zh-CN".to_string()
    }
}

fn resolve_active_tts_label(cfg: &TtsConfig, telem: &LiveVoiceTelemetry) -> String {
    if !cfg.enabled {
        return "muted".to_string();
    }
    let p = cfg.provider.trim().to_ascii_lowercase();
    if p == "cloud" || (p != "local" && cfg.cloud_is_configured()) {
        format!("cloud-openai/{}/{}", cfg.cloud_model, cfg.cloud_voice)
    } else {
        format!(
            "local-windows-tts/{}",
            telem.local_tts_voice.as_deref().unwrap_or("System.Speech")
        )
    }
}
