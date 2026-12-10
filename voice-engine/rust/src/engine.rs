//! Core real-time Voice Mode orchestrator supporting:
//! - Plan A Dual-Source ASR & TTS (Cloud OpenAI-compatible + Local Zero-Config Sherpa-ONNX & Warm Windows TTS)
//! - Simultaneous Dual-Active In-Game Mic Modes:
//!   1. Push-to-Talk (`按住说话`, key `V` or HUD button)
//!   2. Hands-Free Auto-VAD (`自由麦自动收音`) with generation-based Barge-In and Echo Guard.

use crate::asr::{
    discover_local_sherpa_bundle, transcribe_cloud_openai, transcribe_windows_sapi_fallback,
    AsrConfig, DiscoveredSherpaBundle, LocalSherpaSupervisor, SherpaStreamSession,
};
use crate::audio_io::{
    compute_pcm16_peak_and_rms, decode_wav_to_buffer, decode_wav_to_mono_16khz_pcm16, now_epoch_ms,
    probe_audio_devices, AudioDeviceReadiness, CancelableSpeakerPlayer, ContinuousMicHandle,
    MicFrame20ms, MIC_FRAME_SAMPLES_16K,
};
use crate::segmenter::{
    echo_overlap_ratio, evaluate_segment_readiness, sanitize_for_speech, split_tts_clauses,
    SegmentReadiness, SegmenterConfig,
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
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};

const PRE_ROLL_FRAMES_20MS: usize = 16; // 320ms pre-roll so VAD onset never clips initial syllable
const SHERPA_PUSH_BATCH_FRAMES: usize = 4; // 80ms = 1280 samples @ 16kHz
const EVENT_HISTORY_CAP: usize = 128;
const MAX_UTTERANCE_SAMPLES_16K: usize = 16_000 * 30; // 30s safety cap
const STATUS_PROBE_TTL: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VadConfig {
    /// Whether continuous Hands-Free Auto-VAD listening is active alongside Push-to-Talk.
    /// Defaults to `true` so BOTH Push-to-Talk and Hands-Free Auto-VAD work out of the box!
    pub hands_free_enabled: bool,
    /// Master switch for microphone listening (`false` = completely off unless PTT pressed or re-enabled).
    pub voice_input_enabled: bool,
    /// Normal RMS threshold `[0.005..0.25]` for Hands-Free speech onset when companion is silent.
    pub speech_rms_threshold: f32,
    /// Elevated RMS threshold `[0.02..0.45]` required to trigger Hands-Free Barge-In while TTS is playing.
    pub barge_in_rms_threshold: f32,
    /// Enable `<15ms` automatic Barge-In interruption when player speaks over companion TTS.
    pub barge_in_enabled: bool,
    /// Trailing silence (ms) after clause/soft speech to auto-commit in Hands-Free mode.
    pub silence_commit_ms: u64,
    /// Trailing silence (ms) after sentence-ending punctuation (`。！？.!?`) to auto-commit faster.
    pub punctuation_commit_ms: u64,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            hands_free_enabled: true,
            voice_input_enabled: true,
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
    pub sherpa_ready: bool,
    pub sherpa_model_id: Option<String>,
    pub local_tts_ready: bool,
    pub local_tts_voice: Option<String>,
    pub total_utterances: u64,
    pub total_barge_ins: u64,
    pub total_tts_spoken: u64,
}

enum PipelineMsg {
    MicFrame(MicFrame20ms),
    PttStart {
        barged: bool,
    },
    PttStop {
        reply_tx: Sender<Result<Value, String>>,
    },
    PttCancel,
    InjectVadFrames {
        frames: Vec<MicFrame20ms>,
        force_barge_in: bool,
        reply_tx: Sender<Result<Value, String>>,
    },
    SyncMicActivation,
}

type StatusProbe = (
    Instant,
    AudioDeviceReadiness,
    Option<DiscoveredSherpaBundle>,
);
type SynthesizedClause = Result<(Vec<u8>, String), String>;

pub struct VoiceEngine {
    config_path: Option<PathBuf>,
    config: RwLock<VoiceServiceConfig>,
    status_probe: Mutex<Option<StatusProbe>>,
    telemetry: Mutex<LiveVoiceTelemetry>,
    events: Mutex<(u64, VecDeque<VoiceEvent>)>,
    event_cv: Condvar,
    sherpa: Arc<LocalSherpaSupervisor>,
    local_tts: Arc<WarmLocalTtsEngine>,
    speaker: CancelableSpeakerPlayer,
    pipeline_tx: Sender<PipelineMsg>,
    shutdown: Arc<AtomicBool>,
}

impl VoiceEngine {
    pub fn new(config_path: Option<PathBuf>) -> Arc<Self> {
        let initial_cfg = config_path
            .as_ref()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|raw| serde_json::from_str::<VoiceServiceConfig>(&raw).ok())
            .unwrap_or_default();

        let (pipeline_tx, pipeline_rx) = mpsc::channel::<PipelineMsg>();
        let engine = Arc::new(Self::unstarted(config_path, initial_cfg, pipeline_tx));

        // Background warm-up of Local Sherpa-ONNX streaming worker & Warm Windows TTS worker
        let eng_warm_asr = Arc::clone(&engine);
        std::thread::Builder::new()
            .name("mot-voiced-warm-asr".to_string())
            .spawn(move || {
                let cfg = eng_warm_asr.current_config();
                match eng_warm_asr.sherpa.warm_up_inference(
                    cfg.asr.sherpa_worker_path.as_deref(),
                    cfg.asr.sherpa_model_dir.as_deref(),
                ) {
                    Ok((port, bundle)) => {
                        eprintln!(
                            "[mot-voiced] local Sherpa-ONNX warm on 127.0.0.1:{port} model={}",
                            bundle.model_id
                        );
                        if let Ok(mut t) = eng_warm_asr.telemetry.lock() {
                            t.sherpa_ready = true;
                            t.sherpa_model_id = Some(bundle.model_id);
                        }
                    }
                    Err(e) => {
                        eprintln!("[mot-voiced] local Sherpa-ONNX unavailable ({e}), cloud/SAPI fallback active");
                    }
                }
            })
            .ok();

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

        let _ = engine.pipeline_tx.send(PipelineMsg::SyncMicActivation);
        engine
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
            config: RwLock::new(initial_cfg),
            status_probe: Mutex::new(None),
            telemetry: Mutex::new(LiveVoiceTelemetry {
                capture_mode: "none".to_string(),
                ..Default::default()
            }),
            events: Mutex::new((0, VecDeque::with_capacity(EVENT_HISTORY_CAP))),
            event_cv: Condvar::new(),
            sherpa: Arc::new(LocalSherpaSupervisor::new()),
            local_tts: Arc::new(WarmLocalTtsEngine::new()),
            speaker,
            pipeline_tx,
            shutdown: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn current_config(&self) -> VoiceServiceConfig {
        self.config.read().map(|c| c.clone()).unwrap_or_default()
    }

    fn persist_config(&self, cfg: &VoiceServiceConfig) {
        let Some(ref path) = self.config_path else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(pretty) = serde_json::to_string_pretty(cfg) {
            let _ = fs::write(path, pretty);
        }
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
        drop(guard);
        self.event_cv.notify_all();
        ev
    }

    fn status_probe_snapshot(
        &self,
    ) -> (
        VoiceServiceConfig,
        AudioDeviceReadiness,
        Option<DiscoveredSherpaBundle>,
    ) {
        // Config writers take these same locks in the same order. Only status polling
        // and config changes contend on this cache; capture/playback do not take it.
        let mut cache = self
            .status_probe
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let cfg = self.current_config();
        if cache
            .as_ref()
            .is_none_or(|(at, _, _)| at.elapsed() >= STATUS_PROBE_TTL)
        {
            *cache = Some(Self::probe_status(&cfg));
        }
        let (_, devices, bundle) = cache.as_ref().expect("status probe initialized").clone();
        (cfg, devices, bundle)
    }

    fn probe_status(cfg: &VoiceServiceConfig) -> StatusProbe {
        let devices = probe_audio_devices();
        let bundle = discover_local_sherpa_bundle(
            cfg.asr.sherpa_worker_path.as_deref(),
            cfg.asr.sherpa_model_dir.as_deref(),
        );
        (Instant::now(), devices, bundle)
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

        let active_asr_route = resolve_active_asr_label(&cfg.asr, &telem, sherpa_bundle.is_some());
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
            "push_to_talk_enabled": true,
            "barge_in_enabled": cfg.vad.barge_in_enabled,
            "tts_enabled": cfg.tts.enabled,
            "tts_speaking": self.speaker.is_speaking(),
            "active_asr_route": active_asr_route,
            "active_tts_route": active_tts_route,
            "sherpa_discovered": sherpa_bundle.is_some(),
            "sherpa_ready": telem.sherpa_ready,
            "sherpa_model_id": telem.sherpa_model_id.or_else(|| sherpa_bundle.map(|b| b.model_id)),
            "local_tts_ready": telem.local_tts_ready,
            "local_tts_voice": telem.local_tts_voice,
            "mic_hw_active": telem.mic_hw_active,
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

    pub fn update_config(&self, req: &Value) -> Result<Value, String> {
        let mut cfg = self.current_config();

        if let Some(asr) = req.get("asr").and_then(Value::as_object) {
            if let Some(p) = asr.get("provider").and_then(Value::as_str) {
                let p_clean = p.trim().to_ascii_lowercase();
                if matches!(p_clean.as_str(), "auto" | "local" | "cloud") {
                    cfg.asr.provider = p_clean;
                }
            }
            if let Some(u) = asr.get("cloud_base_url").and_then(Value::as_str) {
                cfg.asr.cloud_base_url = u.trim().to_string();
            }
            if let Some(k) = asr.get("cloud_api_key").and_then(Value::as_str) {
                if k != "__KEEP__" {
                    cfg.asr.cloud_api_key = k.trim().to_string();
                }
            }
            if let Some(m) = asr.get("cloud_model").and_then(Value::as_str) {
                if !m.trim().is_empty() {
                    cfg.asr.cloud_model = m.trim().to_string();
                }
            }
            if let Some(st) = asr.get("cloud_api_style").and_then(Value::as_str) {
                if matches!(st, "audio_transcriptions" | "chat_completions_audio") {
                    cfg.asr.cloud_api_style = st.to_string();
                }
            }
            if let Some(lang) = asr.get("language").and_then(Value::as_str) {
                if !lang.trim().is_empty() {
                    cfg.asr.language = lang.trim().to_string();
                }
            }
        }

        let tts_update = req.get("tts").and_then(Value::as_object);
        if let Some(tts) = tts_update {
            if let Some(p) = tts.get("provider").and_then(Value::as_str) {
                let p_clean = p.trim().to_ascii_lowercase();
                if matches!(p_clean.as_str(), "auto" | "local" | "cloud") {
                    cfg.tts.provider = p_clean;
                }
            }
            if let Some(en) = tts.get("enabled").and_then(Value::as_bool) {
                cfg.tts.enabled = en;
            }
            if let Some(u) = tts.get("cloud_base_url").and_then(Value::as_str) {
                cfg.tts.cloud_base_url = u.trim().to_string();
            }
            if let Some(k) = tts.get("cloud_api_key").and_then(Value::as_str) {
                if k != "__KEEP__" {
                    cfg.tts.cloud_api_key = k.trim().to_string();
                }
            }
            if let Some(m) = tts.get("cloud_model").and_then(Value::as_str) {
                if !m.trim().is_empty() {
                    cfg.tts.cloud_model = m.trim().to_string();
                }
            }
            if let Some(v) = tts.get("cloud_voice").and_then(Value::as_str) {
                if !v.trim().is_empty() {
                    cfg.tts.cloud_voice = v.trim().to_string();
                }
            }
            if let Some(sp) = tts.get("speed").and_then(Value::as_f64) {
                cfg.tts.speed = (sp as f32).clamp(0.5, 2.5);
            }
            if let Some(rt) = tts.get("local_rate").and_then(Value::as_i64) {
                cfg.tts.local_rate = (rt as i32).clamp(-6, 8);
            }
        }

        if let Some(vad) = req.get("vad").and_then(Value::as_object) {
            if let Some(hf) = vad.get("hands_free_enabled").and_then(Value::as_bool) {
                cfg.vad.hands_free_enabled = hf;
            }
            if let Some(vi) = vad.get("voice_input_enabled").and_then(Value::as_bool) {
                cfg.vad.voice_input_enabled = vi;
            }
            if let Some(bi) = vad.get("barge_in_enabled").and_then(Value::as_bool) {
                cfg.vad.barge_in_enabled = bi;
            }
            if let Some(th) = vad.get("speech_rms_threshold").and_then(Value::as_f64) {
                cfg.vad.speech_rms_threshold = (th as f32).clamp(0.004, 0.35);
            }
            if let Some(bth) = vad.get("barge_in_rms_threshold").and_then(Value::as_f64) {
                cfg.vad.barge_in_rms_threshold = (bth as f32).clamp(0.015, 0.55);
            }
            if let Some(sc) = vad.get("silence_commit_ms").and_then(Value::as_u64) {
                cfg.vad.silence_commit_ms = sc.clamp(220, 3_000);
            }
        }

        self.apply_config(&cfg, tts_update.is_some_and(|tts| !tts.is_empty()));
        Ok(self.status_json(u64::MAX))
    }

    pub fn update_mode(&self, req: &Value) -> Result<Value, String> {
        let mut cfg = self.current_config();
        if let Some(mode) = req.get("mode").and_then(Value::as_str) {
            match mode.trim() {
                "dual" | "dual_active" | "hands_free_vad" | "both" => {
                    cfg.vad.voice_input_enabled = true;
                    cfg.vad.hands_free_enabled = true;
                }
                "ptt" | "push_to_talk" | "ptt_only" | "push_to_talk_only" => {
                    cfg.vad.voice_input_enabled = true;
                    cfg.vad.hands_free_enabled = false;
                }
                "off" | "disabled" => {
                    cfg.vad.voice_input_enabled = false;
                    cfg.vad.hands_free_enabled = false;
                }
                other => return Err(format!("unsupported_voice_mode: {other}")),
            }
        }
        if let Some(hf) = req.get("hands_free_enabled").and_then(Value::as_bool) {
            cfg.vad.hands_free_enabled = hf;
            if hf {
                cfg.vad.voice_input_enabled = true;
            }
        }
        if let Some(tts_en) = req.get("tts_enabled").and_then(Value::as_bool) {
            cfg.tts.enabled = tts_en;
        }
        if let Some(bi_en) = req.get("barge_in_enabled").and_then(Value::as_bool) {
            cfg.vad.barge_in_enabled = bi_en;
        }

        self.apply_config(&cfg, false);

        let label = if !cfg.vad.voice_input_enabled {
            "off"
        } else if cfg.vad.hands_free_enabled {
            "dual_active"
        } else {
            "push_to_talk_only"
        };
        self.emit_event(VoiceEvent {
            seq: 0,
            timestamp_ms: 0,
            kind: "mode_changed".to_string(),
            text: None,
            trigger_mode: Some(label.to_string()),
            engine: None,
            barge_in: false,
            latency_ms: None,
            detail: Some(format!(
                "hands_free={} tts={}",
                cfg.vad.hands_free_enabled, cfg.tts.enabled
            )),
        });
        Ok(self.status_json(u64::MAX))
    }

    fn apply_config(&self, cfg: &VoiceServiceConfig, reset_tts_cooldown: bool) {
        {
            let mut cache = self
                .status_probe
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            self.speaker.set_muted(!cfg.tts.enabled);
            if let Ok(mut w) = self.config.write() {
                if reset_tts_cooldown {
                    self.local_tts.reset_cloud_cooldown();
                }
                *w = cfg.clone();
            }
            *cache = None;
        }
        self.persist_config(cfg);
        let _ = self.pipeline_tx.send(PipelineMsg::SyncMicActivation);
    }

    pub fn ptt_start(&self) -> Result<Value, String> {
        if !self.current_config().vad.voice_input_enabled {
            return Err("voice_input_disabled".to_string());
        }
        let mut interrupted = false;
        if self.speaker.stop_immediately() {
            interrupted = true;
            self.record_barge_in("push_to_talk");
        }
        self.pipeline_tx
            .send(PipelineMsg::PttStart {
                barged: interrupted,
            })
            .map_err(|_| "voice_pipeline_closed".to_string())?;
        Ok(json!({
            "ok": true,
            "capturing": true,
            "capture_mode": "push_to_talk",
            "barge_in_triggered": interrupted,
        }))
    }

    pub fn ptt_stop(&self) -> Result<Value, String> {
        let (tx, rx) = mpsc::channel();
        self.pipeline_tx
            .send(PipelineMsg::PttStop { reply_tx: tx })
            .map_err(|_| "voice_pipeline_closed".to_string())?;
        rx.recv_timeout(Duration::from_secs(12))
            .map_err(|_| "ptt_finalize_timeout".to_string())?
    }

    pub fn ptt_cancel(&self) -> Result<Value, String> {
        self.pipeline_tx
            .send(PipelineMsg::PttCancel)
            .map_err(|_| "voice_pipeline_closed".to_string())?;
        Ok(json!({ "ok": true, "canceled": true }))
    }

    pub fn trigger_barge_in(&self, reason: &str) -> Value {
        let was_speaking = self.speaker.stop_immediately();
        if was_speaking {
            self.record_barge_in(reason);
        }
        json!({
            "ok": true,
            "was_speaking": was_speaking,
            "tts_speaking": false,
        })
    }

    fn record_barge_in(&self, reason: &str) {
        if let Ok(mut t) = self.telemetry.lock() {
            t.total_barge_ins += 1;
        }
        self.emit_event(VoiceEvent {
            seq: 0,
            timestamp_ms: 0,
            kind: "barge_in".to_string(),
            text: None,
            trigger_mode: Some(reason.to_string()),
            engine: None,
            barge_in: true,
            latency_ms: Some(0),
            detail: Some(format!("interrupted active TTS playback ({reason})")),
        });
    }

    /// Synthesizes & speaks `raw_text` asynchronously across clause boundaries with `<15ms` Barge-In cancelability.
    pub fn speak_text(self: &Arc<Self>, raw_text: &str, interrupt: bool) -> Result<Value, String> {
        let cfg = self.current_config();
        if !cfg.tts.enabled {
            return Ok(json!({
                "ok": true,
                "skipped": true,
                "reason": "tts_disabled",
            }));
        }
        let clauses = split_tts_clauses(raw_text);
        if clauses.is_empty() {
            return Ok(json!({
                "ok": true,
                "skipped": true,
                "reason": "non_verbal_symbol_only",
            }));
        }
        let clean_joined = sanitize_for_speech(raw_text);
        let play_gen = if interrupt {
            self.speaker.next_generation()
        } else {
            self.speaker.current_generation()
        };

        if let Ok(mut t) = self.telemetry.lock() {
            t.last_tts_text = clean_joined.clone();
            t.last_tts_started_ms = now_epoch_ms();
        }

        let eng = Arc::clone(self);
        let job_guard = self.speaker.begin_tts_job();
        let clauses_for_worker = clauses.clone();
        let clean_for_event = clean_joined.clone();
        std::thread::Builder::new()
            .name("mot-voiced-tts-play".to_string())
            .spawn(move || {
                std::thread::scope(|scope| {
                    // Report playback inactive before scope joins any in-flight (blocking) synthesis.
                    let _tts_job_guard = job_guard;
                    eng.play_tts_clauses(scope, &clauses_for_worker, &clean_for_event, play_gen);
                });
            })
            .map_err(|e| format!("spawn_tts_thread_failed: {e}"))?;

        Ok(json!({
            "ok": true,
            "speaking": true,
            "generation": play_gen,
            "clauses": clauses,
            "sanitized_text": clean_joined,
        }))
    }

    fn play_tts_clauses<'a>(
        &'a self,
        scope: &'a std::thread::Scope<'a, '_>,
        clauses: &'a [String],
        text: &str,
        play_gen: u64,
    ) {
        let started_at = Instant::now();
        let mut last_engine = None;
        let mut lookahead = None;
        let current =
            move || self.speaker.current_generation() == play_gen && !self.speaker.is_muted();
        let synthesize = move |clause: &str| {
            let cfg = self.current_config();
            current().then(|| self.local_tts.synthesize_wav(&cfg.tts, clause))
        };
        let emit = |kind: &str, engine, detail| {
            self.emit_event(VoiceEvent {
                seq: 0,
                timestamp_ms: 0,
                kind: kind.to_string(),
                text: (kind != "error").then(|| text.to_string()),
                trigger_mode: None,
                engine,
                barge_in: kind == "tts_interrupted",
                latency_ms: matches!(kind, "tts_started" | "tts_finished")
                    .then(|| started_at.elapsed().as_millis() as u64),
                detail,
            });
        };
        for (index, clause) in clauses.iter().enumerate() {
            let result = if !current() {
                None
            } else if let Some(rx) = lookahead.take() {
                wait_for_tts_clause(rx, current)
            } else {
                synthesize(clause)
            };
            if !current() || result.is_none() {
                if last_engine.is_some() {
                    emit("tts_interrupted", last_engine, None);
                }
                return;
            }
            let (wav_bytes, engine) = match result.expect("current clause synthesis completed") {
                Ok(audio) => audio,
                Err(e) => {
                    eprintln!("[mot-voiced] TTS synthesis failed: {e}");
                    emit("error", None, Some(format!("tts_error: {e}")));
                    return;
                }
            };
            if last_engine.is_none() {
                if let Ok(mut t) = self.telemetry.lock() {
                    t.last_tts_engine = engine.clone();
                    t.total_tts_spoken += 1;
                }
                emit("tts_started", Some(engine.clone()), None);
            }
            last_engine = Some(engine);

            if let Some(next) = clauses.get(index + 1).filter(|_| current()) {
                let (tx, rx) = mpsc::sync_channel(1);
                // At most one future clause is in flight. If a thread cannot be
                // started, the next iteration synthesizes on the playback worker.
                if std::thread::Builder::new()
                    .name("mot-voiced-tts-lookahead".to_string())
                    .spawn_scoped(scope, move || {
                        let _ = tx.send(synthesize(next));
                    })
                    .is_ok()
                {
                    lookahead = Some(rx);
                }
            }
            match self.speaker.play_wav_bytes_blocking(&wav_bytes, play_gen) {
                Ok(true) => {}
                Ok(false) => {
                    emit("tts_interrupted", last_engine, None);
                    return;
                }
                Err(e) => {
                    eprintln!("[mot-voiced] speaker play error: {e}");
                    return;
                }
            }
        }
        if last_engine.is_some() {
            emit(
                if current() {
                    "tts_finished"
                } else {
                    "tts_interrupted"
                },
                last_engine,
                None,
            );
        }
    }

    pub fn stop_tts(&self) -> Value {
        let was_speaking = self.speaker.stop_immediately();
        json!({
            "ok": true,
            "was_speaking": was_speaking,
            "tts_speaking": false,
        })
    }

    /// Synthesizes `raw_text` directly to WAV bytes (without speaker playback) and returns base64 WAV + duration.
    pub fn synthesize_only(&self, raw_text: &str) -> Result<Value, String> {
        let clean = sanitize_for_speech(raw_text);
        if clean.is_empty() {
            return Err("tts_text_empty_after_sanitize".to_string());
        }
        let started = Instant::now();
        let cfg = self.current_config();
        let (wav_bytes, engine_tag) = self.local_tts.synthesize_wav(&cfg.tts, &clean)?;
        let buf = decode_wav_to_buffer(&wav_bytes)?;
        let duration_ms = ((buf.samples.len() as f64 / f64::from(buf.channels.max(1)))
            / f64::from(buf.sample_rate_hz.max(1))
            * 1000.0) as u64;
        Ok(json!({
            "ok": true,
            "text": clean,
            "engine": engine_tag,
            "synth_latency_ms": started.elapsed().as_millis() as u64,
            "duration_ms": duration_ms,
            "sample_rate_hz": buf.sample_rate_hz,
            "wav_bytes_len": wav_bytes.len(),
            "wav_base64": BASE64_STANDARD.encode(&wav_bytes),
        }))
    }

    /// Feeds real `.wav` audio (from file path or `wav_base64`) through either the Push-to-Talk
    /// or Hands-Free Auto-VAD (+ Barge-In) + real ASR pipeline for deterministic acoustic E2E testing!
    pub fn inject_wav(&self, req: &Value) -> Result<Value, String> {
        let wav_bytes = if let Some(b64) = req
            .get("wav_base64")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            BASE64_STANDARD
                .decode(b64.trim())
                .map_err(|e| format!("invalid_wav_base64: {e}"))?
        } else if let Some(path) = req
            .get("wav_path")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            fs::read(path.trim()).map_err(|e| format!("read_wav_path_failed ({path}): {e}"))?
        } else {
            return Err("either_wav_path_or_wav_base64_required".to_string());
        };

        let pcm_16k = decode_wav_to_mono_16khz_pcm16(&wav_bytes)?;
        if pcm_16k.is_empty() {
            return Err("injected_wav_contains_zero_samples".to_string());
        }

        let mode = req
            .get("mode")
            .and_then(Value::as_str)
            .unwrap_or("ptt")
            .trim()
            .to_ascii_lowercase();
        let force_barge_in = req
            .get("barge_in")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        if mode == "vad" || mode == "hands_free" || mode == "hands_free_vad" {
            let mut frames = Vec::with_capacity(pcm_16k.len() / MIC_FRAME_SAMPLES_16K + 40);
            for chunk in pcm_16k.chunks(MIC_FRAME_SAMPLES_16K) {
                let mut padded = chunk.to_vec();
                if padded.len() < MIC_FRAME_SAMPLES_16K {
                    padded.resize(MIC_FRAME_SAMPLES_16K, 0);
                }
                let (mut peak, mut rms) = compute_pcm16_peak_and_rms(&padded);
                if force_barge_in && rms > 0.015 {
                    peak = peak.max(0.45);
                    rms = rms.max(0.14);
                }
                frames.push(MicFrame20ms {
                    samples_i16: padded,
                    peak,
                    rms,
                });
            }
            // Append 680ms of trailing silence (34 x 20ms frames) so Hands-Free VAD pause segmenter commits naturally!
            for _ in 0..34 {
                frames.push(MicFrame20ms {
                    samples_i16: vec![0i16; MIC_FRAME_SAMPLES_16K],
                    peak: 0.0,
                    rms: 0.0,
                });
            }

            let (tx, rx) = mpsc::channel();
            self.pipeline_tx
                .send(PipelineMsg::InjectVadFrames {
                    frames,
                    force_barge_in,
                    reply_tx: tx,
                })
                .map_err(|_| "voice_pipeline_closed".to_string())?;
            return rx
                .recv_timeout(Duration::from_secs(15))
                .map_err(|_| "inject_vad_timeout".to_string())?;
        }

        // Default `"ptt"` mode: simulates holding `V`, streaming real audio to ASR, and releasing `V`
        let started = Instant::now();
        let mut barge_in_triggered = false;
        if self.speaker.stop_immediately() {
            barge_in_triggered = true;
            self.record_barge_in("push_to_talk");
        }
        let cfg = self.current_config();
        let (transcript, engine_used) =
            self.transcribe_utterance_pcm(&cfg.asr, &pcm_16k, "push_to_talk", true)?;
        let elapsed_ms = started.elapsed().as_millis() as u64;
        let ev = self.commit_final_utterance(
            &transcript,
            "push_to_talk",
            &engine_used,
            barge_in_triggered,
            elapsed_ms,
        );
        Ok(json!({
            "ok": true,
            "mode": "push_to_talk",
            "text": transcript,
            "asr_engine": engine_used,
            "barge_in_triggered": barge_in_triggered,
            "latency_ms": elapsed_ms,
            "event_seq": ev.map(|e| e.seq),
        }))
    }

    fn transcribe_utterance_pcm(
        &self,
        asr_cfg: &AsrConfig,
        pcm_16k: &[i16],
        trigger_mode: &str,
        emit_partials: bool,
    ) -> Result<(String, String), String> {
        let route = asr_cfg.provider.trim().to_ascii_lowercase();
        if route == "cloud" || (route != "local" && asr_cfg.cloud_is_configured()) {
            match transcribe_cloud_openai(asr_cfg, pcm_16k) {
                Ok(res) => return Ok(res),
                Err(e) if route == "cloud" => return Err(e),
                Err(e) => {
                    eprintln!(
                        "[mot-voiced] cloud STT failed ({e}), falling back to local Sherpa-ONNX"
                    );
                }
            }
        }
        self.transcribe_local_pcm(asr_cfg, pcm_16k, trigger_mode, emit_partials)
    }

    fn transcribe_local_pcm(
        &self,
        asr_cfg: &AsrConfig,
        pcm_16k: &[i16],
        trigger_mode: &str,
        emit_partials: bool,
    ) -> Result<(String, String), String> {
        let sess_id = format!("utt-{}", now_epoch_ms());
        match self
            .sherpa
            .transcribe_pcm16_batch(asr_cfg, &sess_id, pcm_16k, |partial| {
                if emit_partials {
                    self.update_partial_subtitle(partial, trigger_mode);
                }
            }) {
            Ok((txt, eng)) => {
                if let Ok(mut t) = self.telemetry.lock() {
                    t.sherpa_ready = true;
                }
                Ok((txt, eng))
            }
            Err(sherpa_err) => {
                eprintln!(
                    "[mot-voiced] Sherpa-ONNX failed ({sherpa_err}), falling back to Windows SAPI"
                );
                transcribe_windows_sapi_fallback(pcm_16k)
            }
        }
    }

    fn update_partial_subtitle(&self, partial: &str, trigger_mode: &str) {
        let cleaned = partial.trim();
        if cleaned.is_empty() {
            return;
        }
        if let Ok(mut t) = self.telemetry.lock() {
            if t.partial_text == cleaned {
                return;
            }
            t.partial_text = cleaned.to_string();
        }
        self.emit_event(VoiceEvent {
            seq: 0,
            timestamp_ms: 0,
            kind: "asr_partial".to_string(),
            text: Some(cleaned.to_string()),
            trigger_mode: Some(trigger_mode.to_string()),
            engine: None,
            barge_in: false,
            latency_ms: None,
            detail: None,
        });
    }

    fn commit_final_utterance(
        &self,
        raw_text: &str,
        trigger_mode: &str,
        asr_engine: &str,
        barge_in: bool,
        latency_ms: u64,
    ) -> Option<VoiceEvent> {
        let cleaned = raw_text.trim().to_string();
        if let Ok(mut t) = self.telemetry.lock() {
            t.partial_text.clear();
            t.capturing = false;
            t.capture_mode = "none".to_string();
        }
        if cleaned.is_empty() {
            return None;
        }

        // Speaker-to-Mic Acoustic Echo Guard for Hands-Free VAD:
        // Only suppress when capture overlapped active speaker output (or <420ms acoustic tail)
        // AND ordered bigram/substring match >= 85% with what the companion just spoke!
        if trigger_mode == "hands_free_vad"
            && !barge_in
            && self.speaker.ms_since_last_speech() < 420
        {
            let recent_tts = self
                .telemetry
                .lock()
                .map(|t| t.last_tts_text.clone())
                .unwrap_or_default();
            if !recent_tts.is_empty() && echo_overlap_ratio(&cleaned, &recent_tts) >= 0.85 {
                eprintln!("[mot-voiced] suppressed speaker acoustic self-echo: {cleaned}");
                return None;
            }
        }

        if let Ok(mut t) = self.telemetry.lock() {
            t.last_final_text = cleaned.clone();
            t.last_asr_engine = asr_engine.to_string();
            t.total_utterances += 1;
        }
        Some(self.emit_event(VoiceEvent {
            seq: 0,
            timestamp_ms: 0,
            kind: "asr_final".to_string(),
            text: Some(cleaned),
            trigger_mode: Some(trigger_mode.to_string()),
            engine: Some(asr_engine.to_string()),
            barge_in,
            latency_ms: Some(latency_ms),
            detail: None,
        }))
    }

    fn run_pipeline_loop(self: Arc<Self>, rx: Receiver<PipelineMsg>) {
        let mut hw_mic: Option<ContinuousMicHandle> = None;
        let mut pre_roll: VecDeque<Vec<i16>> = VecDeque::with_capacity(PRE_ROLL_FRAMES_20MS);
        let mut active_capture: Option<ActiveUtteranceCapture> = None;
        let mut consecutive_speech_frames: usize = 0;
        let mut consecutive_barge_frames: usize = 0;

        while !self.shutdown.load(Ordering::Acquire) {
            let msg = match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(m) => m,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };

            match msg {
                PipelineMsg::SyncMicActivation => {
                    let cfg = self.current_config();
                    if active_capture
                        .as_ref()
                        .is_some_and(|cap| !cap.kind.allowed(&cfg.vad))
                    {
                        if let Some(cap) = active_capture.take() {
                            cap.cancel();
                        }
                        self.clear_capture_telemetry();
                        pre_roll.clear();
                    }
                    if !cfg.vad.voice_input_enabled {
                        pre_roll.clear();
                    }
                    if !cfg.vad.hands_free_enabled {
                        consecutive_speech_frames = 0;
                        consecutive_barge_frames = 0;
                    }
                    if cfg.vad.voice_input_enabled {
                        if hw_mic.is_none() {
                            let (frame_tx, frame_rx) = mpsc::channel::<MicFrame20ms>();
                            match ContinuousMicHandle::start(frame_tx) {
                                Ok(handle) => {
                                    let dev_name = handle.device_name.clone();
                                    hw_mic = Some(handle);
                                    if let Ok(mut t) = self.telemetry.lock() {
                                        t.mic_hw_active = true;
                                        t.mic_device_name = Some(dev_name);
                                    }
                                    let pipe_tx = self.pipeline_tx.clone();
                                    std::thread::Builder::new()
                                        .name("mot-voiced-mic-forwarder".to_string())
                                        .spawn(move || {
                                            while let Ok(frame) = frame_rx.recv() {
                                                if pipe_tx
                                                    .send(PipelineMsg::MicFrame(frame))
                                                    .is_err()
                                                {
                                                    break;
                                                }
                                            }
                                        })
                                        .ok();
                                }
                                Err(e) => {
                                    if let Ok(mut t) = self.telemetry.lock() {
                                        t.mic_hw_active = false;
                                    }
                                    eprintln!("[mot-voiced] physical mic capture inactive ({e}); virtual/injected audio ready");
                                }
                            }
                        }
                    } else if let Some(handle) = hw_mic.take() {
                        handle.stop();
                        if let Ok(mut t) = self.telemetry.lock() {
                            t.mic_hw_active = false;
                            t.mic_peak = 0.0;
                            t.mic_rms = 0.0;
                        }
                    }
                }

                PipelineMsg::PttStart { barged } => {
                    let cfg = self.current_config();
                    if !CaptureKind::PushToTalk.allowed(&cfg.vad)
                        || active_capture
                            .as_ref()
                            .is_some_and(|cap| cap.kind == CaptureKind::PushToTalk)
                    {
                        continue;
                    }
                    if let Some(prev) = active_capture.take() {
                        prev.cancel();
                    }
                    consecutive_speech_frames = 0;
                    consecutive_barge_frames = 0;
                    let mut cap = ActiveUtteranceCapture::start(
                        &self.sherpa,
                        &cfg.asr,
                        CaptureKind::PushToTalk,
                        barged,
                    );
                    // Include last 160ms (8 frames) of pre-roll so early consonant right as V is pressed is preserved
                    for frame in pre_roll.iter().rev().take(8).rev() {
                        if let Some(partial) = cap.push_frame_20ms(frame) {
                            self.update_partial_subtitle(&partial, "push_to_talk");
                        }
                    }
                    pre_roll.clear();
                    if let Ok(mut t) = self.telemetry.lock() {
                        t.capturing = true;
                        t.capture_mode = "push_to_talk".to_string();
                        t.partial_text.clear();
                    }
                    self.emit_event(VoiceEvent {
                        seq: 0,
                        timestamp_ms: 0,
                        kind: "ptt_started".to_string(),
                        text: None,
                        trigger_mode: Some("push_to_talk".to_string()),
                        engine: None,
                        barge_in: false,
                        latency_ms: None,
                        detail: None,
                    });
                    active_capture = Some(cap);
                }

                PipelineMsg::PttStop { reply_tx } => {
                    let Some(cap) =
                        take_capture_of_kind(&mut active_capture, CaptureKind::PushToTalk)
                    else {
                        let _ = reply_tx.send(Ok(json!({
                            "ok": true,
                            "text": "",
                            "empty": true,
                        })));
                        continue;
                    };
                    let started = cap.started_at;
                    let cfg = self.current_config();
                    if !cap.kind.allowed(&cfg.vad) {
                        cap.cancel();
                        self.clear_capture_telemetry();
                        let _ = reply_tx.send(Ok(json!({"ok": true, "text": "", "empty": true})));
                        continue;
                    }
                    let res = cap.finalize(&self, &cfg.asr);
                    match res {
                        Ok((txt, engine_used, barged)) => {
                            let elapsed_ms = started.elapsed().as_millis() as u64;
                            let ev = self.commit_final_utterance(
                                &txt,
                                "push_to_talk",
                                &engine_used,
                                barged,
                                elapsed_ms,
                            );
                            let _ = reply_tx.send(Ok(json!({
                                "ok": true,
                                "text": txt,
                                "asr_engine": engine_used,
                                "barge_in_triggered": barged,
                                "latency_ms": elapsed_ms,
                                "event_seq": ev.map(|e| e.seq),
                            })));
                        }
                        Err(e) => {
                            if let Ok(mut t) = self.telemetry.lock() {
                                t.capturing = false;
                                t.capture_mode = "none".to_string();
                                t.partial_text.clear();
                            }
                            let _ = reply_tx.send(Err(e));
                        }
                    }
                }

                PipelineMsg::PttCancel => {
                    if let Some(cap) =
                        take_capture_of_kind(&mut active_capture, CaptureKind::PushToTalk)
                    {
                        cap.cancel();
                        self.clear_capture_telemetry();
                    }
                }

                PipelineMsg::MicFrame(frame) => {
                    self.process_one_mic_frame(
                        frame,
                        &mut pre_roll,
                        &mut active_capture,
                        &mut consecutive_speech_frames,
                        &mut consecutive_barge_frames,
                        false,
                    );
                }

                PipelineMsg::InjectVadFrames {
                    frames,
                    force_barge_in,
                    reply_tx,
                } => {
                    let seq_before = self.events.lock().map(|g| g.0).unwrap_or(0);
                    let started = Instant::now();
                    for frame in frames {
                        self.process_one_mic_frame(
                            frame,
                            &mut pre_roll,
                            &mut active_capture,
                            &mut consecutive_speech_frames,
                            &mut consecutive_barge_frames,
                            force_barge_in,
                        );
                    }
                    // If still open at the end of injected frames, finalize cleanly
                    if let Some(cap) = active_capture.take() {
                        if cap.kind == CaptureKind::HandsFreeVad {
                            let cfg = self.current_config();
                            let barged = cap.barge_in_triggered;
                            if let Ok((txt, eng, _)) = cap.finalize(&self, &cfg.asr) {
                                self.commit_final_utterance(
                                    &txt,
                                    "hands_free_vad",
                                    &eng,
                                    barged,
                                    started.elapsed().as_millis() as u64,
                                );
                            }
                        } else {
                            active_capture = Some(cap);
                        }
                    }

                    let (final_ev, had_barge_in) = self
                        .events
                        .lock()
                        .map(|g| {
                            let new_evs: Vec<&VoiceEvent> =
                                g.1.iter().filter(|e| e.seq > seq_before).collect();
                            let barged = new_evs.iter().any(|e| e.kind == "barge_in" || e.barge_in);
                            let fin = new_evs
                                .iter()
                                .rev()
                                .find(|e| e.kind == "asr_final")
                                .map(|e| (*e).clone());
                            (fin, barged)
                        })
                        .unwrap_or((None, false));

                    let _ = reply_tx.send(Ok(json!({
                        "ok": true,
                        "mode": "hands_free_vad",
                        "barge_in_triggered": had_barge_in,
                        "text": final_ev.as_ref().and_then(|e| e.text.clone()).unwrap_or_default(),
                        "asr_engine": final_ev.as_ref().and_then(|e| e.engine.clone()).unwrap_or_default(),
                        "event_seq": final_ev.as_ref().map(|e| e.seq),
                        "latency_ms": started.elapsed().as_millis() as u64,
                    })));
                }
            }
        }
    }

    fn clear_capture_telemetry(&self) {
        if let Ok(mut t) = self.telemetry.lock() {
            t.capturing = false;
            t.capture_mode = "none".to_string();
            t.partial_text.clear();
        }
    }

    fn process_one_mic_frame(
        &self,
        frame: MicFrame20ms,
        pre_roll: &mut VecDeque<Vec<i16>>,
        active_capture: &mut Option<ActiveUtteranceCapture>,
        consecutive_speech_frames: &mut usize,
        consecutive_barge_frames: &mut usize,
        force_barge_allowance: bool,
    ) {
        if let Ok(mut t) = self.telemetry.lock() {
            // Smooth visual meter decay so the in-game volume bar looks crisp at 15Hz polling
            t.mic_peak = frame.peak.max(t.mic_peak * 0.72);
            t.mic_rms = frame.rms.max(t.mic_rms * 0.72);
        }

        let cfg = self.current_config();
        if active_capture
            .as_ref()
            .is_some_and(|cap| !cap.kind.allowed(&cfg.vad))
        {
            if let Some(cap) = active_capture.take() {
                cap.cancel();
            }
            self.clear_capture_telemetry();
            pre_roll.clear();
        }
        if !cfg.vad.voice_input_enabled {
            return;
        }

        // Case 1: Already capturing an active utterance (either Push-to-Talk or Hands-Free VAD)
        if let Some(mut cap) = active_capture.take() {
            let mode_str = cap.kind.as_str();
            if let Some(partial) = cap.push_frame_20ms(&frame.samples_i16) {
                self.update_partial_subtitle(&partial, mode_str);
            }

            if cap.kind == CaptureKind::PushToTalk {
                if cap.all_pcm_16k.len() >= MAX_UTTERANCE_SAMPLES_16K {
                    let started = cap.started_at;
                    if let Ok((txt, eng, barged)) = cap.finalize(self, &cfg.asr) {
                        self.commit_final_utterance(
                            &txt,
                            "push_to_talk",
                            &eng,
                            barged,
                            started.elapsed().as_millis() as u64,
                        );
                    }
                } else {
                    *active_capture = Some(cap);
                }
                return;
            }

            // Hands-Free Auto-VAD endpointing using `segmenter.rs` (`evaluate_segment_readiness`)
            let is_voice_frame = frame.rms >= cfg.vad.speech_rms_threshold * 0.75;
            if is_voice_frame {
                cap.trailing_silence_ms = 0;
                cap.voiced_ms += 20;
            } else {
                cap.trailing_silence_ms += 20;
            }
            cap.elapsed_ms += 20;

            let seg_cfg = SegmenterConfig {
                punctuation_pause_ms: cfg.vad.punctuation_commit_ms,
                soft_pause_ms: cfg.vad.silence_commit_ms,
                min_soft_chars: 1,
                max_segment_ms: 14_000,
                max_pending_chars: 110,
            };
            let current_partial = cap.latest_partial_text();
            let readiness = evaluate_segment_readiness(
                &current_partial,
                cap.trailing_silence_ms,
                cap.elapsed_ms,
                &seg_cfg,
            );
            let energy_fallback_commit = current_partial.is_empty()
                && cap.voiced_ms >= 180
                && cap.trailing_silence_ms >= cfg.vad.silence_commit_ms + 160;
            let noise_abort =
                current_partial.is_empty() && cap.voiced_ms < 140 && cap.trailing_silence_ms >= 480;

            if noise_abort {
                cap.cancel();
                if let Ok(mut t) = self.telemetry.lock() {
                    t.capturing = false;
                    t.capture_mode = "none".to_string();
                    t.partial_text.clear();
                }
                return;
            }

            if readiness != SegmentReadiness::Hold
                || energy_fallback_commit
                || cap.all_pcm_16k.len() >= MAX_UTTERANCE_SAMPLES_16K
            {
                let started = cap.started_at;
                let barged = cap.barge_in_triggered;
                if let Ok((txt, eng, _)) = cap.finalize(self, &cfg.asr) {
                    self.commit_final_utterance(
                        &txt,
                        "hands_free_vad",
                        &eng,
                        barged,
                        started.elapsed().as_millis() as u64,
                    );
                }
            } else {
                *active_capture = Some(cap);
            }
            return;
        }

        // Case 2: Idle — maintain 320ms pre-roll ring buffer and monitor Hands-Free Auto-VAD + Barge-In!
        if pre_roll.len() >= PRE_ROLL_FRAMES_20MS {
            pre_roll.pop_front();
        }
        pre_roll.push_back(frame.samples_i16);

        if !cfg.vad.voice_input_enabled || !cfg.vad.hands_free_enabled {
            *consecutive_speech_frames = 0;
            *consecutive_barge_frames = 0;
            return;
        }

        let tts_active_or_tail =
            self.speaker.is_speaking() || self.speaker.ms_since_last_speech() < 220;

        if tts_active_or_tail {
            *consecutive_speech_frames = 0;
            if !cfg.vad.barge_in_enabled && !force_barge_allowance {
                *consecutive_barge_frames = 0;
                return;
            }
            let barge_thresh = cfg
                .vad
                .barge_in_rms_threshold
                .max(cfg.vad.speech_rms_threshold * 2.4);
            if frame.rms >= barge_thresh {
                *consecutive_barge_frames += 1;
            } else {
                *consecutive_barge_frames = consecutive_barge_frames.saturating_sub(1);
            }
            // The score reaches five after at least 100ms of qualifying frames.
            // This detection window precedes the output callback and device buffering.
            if *consecutive_barge_frames >= 5 {
                *consecutive_barge_frames = 0;
                let was_speaking = self.speaker.stop_immediately();
                if was_speaking {
                    self.record_barge_in("hands_free_barge_in");
                }
                let mut cap = ActiveUtteranceCapture::start(
                    &self.sherpa,
                    &cfg.asr,
                    CaptureKind::HandsFreeVad,
                    was_speaking,
                );
                for pr in pre_roll.drain(..) {
                    if let Some(partial) = cap.push_frame_20ms(&pr) {
                        self.update_partial_subtitle(&partial, "hands_free_vad");
                    }
                }
                if let Ok(mut t) = self.telemetry.lock() {
                    t.capturing = true;
                    t.capture_mode = "hands_free_vad".to_string();
                    t.partial_text.clear();
                }
                self.emit_event(VoiceEvent {
                    seq: 0,
                    timestamp_ms: 0,
                    kind: "vad_started".to_string(),
                    text: None,
                    trigger_mode: Some("hands_free_vad".to_string()),
                    engine: None,
                    barge_in: was_speaking,
                    latency_ms: None,
                    detail: None,
                });
                *active_capture = Some(cap);
            }
            return;
        }

        // Companion is silent -> Normal sensitive Hands-Free speech onset (3 frames = 60ms)
        *consecutive_barge_frames = 0;
        if frame.rms >= cfg.vad.speech_rms_threshold {
            *consecutive_speech_frames += 1;
        } else {
            *consecutive_speech_frames = 0;
        }

        if *consecutive_speech_frames >= 3 {
            *consecutive_speech_frames = 0;
            let mut cap = ActiveUtteranceCapture::start(
                &self.sherpa,
                &cfg.asr,
                CaptureKind::HandsFreeVad,
                false,
            );
            for pr in pre_roll.drain(..) {
                if let Some(partial) = cap.push_frame_20ms(&pr) {
                    self.update_partial_subtitle(&partial, "hands_free_vad");
                }
            }
            if let Ok(mut t) = self.telemetry.lock() {
                t.capturing = true;
                t.capture_mode = "hands_free_vad".to_string();
                t.partial_text.clear();
            }
            self.emit_event(VoiceEvent {
                seq: 0,
                timestamp_ms: 0,
                kind: "vad_started".to_string(),
                text: None,
                trigger_mode: Some("hands_free_vad".to_string()),
                engine: None,
                barge_in: false,
                latency_ms: None,
                detail: None,
            });
            *active_capture = Some(cap);
        }
    }
}

fn wait_for_tts_clause(
    rx: Receiver<Option<SynthesizedClause>>,
    is_current: impl Fn() -> bool,
) -> Option<SynthesizedClause> {
    while is_current() {
        match rx.recv_timeout(Duration::from_millis(8)) {
            Ok(result) => return result,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Some(Err("tts_lookahead_disconnected".to_string()));
            }
        }
    }
    None
}

#[cfg(test)]
#[test]
fn status_wait_skips_mismatched_cursors_wakes_on_events_and_times_out() {
    let (tx, _rx) = mpsc::channel();
    let engine = VoiceEngine::unstarted(None, VoiceServiceConfig::default(), tx);
    *engine.status_probe.lock().unwrap() = Some((
        Instant::now(),
        AudioDeviceReadiness {
            input_ready: false,
            input_device_name: None,
            input_reason: None,
            available_inputs: Vec::new(),
            output_ready: false,
            output_device_name: None,
            output_reason: None,
            available_outputs: Vec::new(),
        },
        None,
    ));
    let emit = || {
        engine.emit_event(VoiceEvent {
            seq: 0,
            timestamp_ms: 0,
            kind: "barge_in".into(),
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

#[cfg(test)]
#[test]
fn invalidated_tts_generation_does_not_consume_prefetched_audio() {
    let speaker = CancelableSpeakerPlayer::new();
    let generation = speaker.current_generation();
    let is_current = || speaker.current_generation() == generation && !speaker.is_muted();
    let (tx, rx) = mpsc::sync_channel(1);
    tx.send(Some(Ok((vec![1, 2, 3], "prefetched".into()))))
        .unwrap();
    speaker.stop_immediately();
    assert!(wait_for_tts_clause(rx, is_current).is_none());
}

impl Drop for VoiceEngine {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        self.speaker.stop_immediately();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaptureKind {
    PushToTalk,
    HandsFreeVad,
}

impl CaptureKind {
    fn allowed(self, vad: &VadConfig) -> bool {
        vad.voice_input_enabled && (self == Self::PushToTalk || vad.hands_free_enabled)
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::PushToTalk => "push_to_talk",
            Self::HandsFreeVad => "hands_free_vad",
        }
    }
}

fn take_capture_of_kind(
    active: &mut Option<ActiveUtteranceCapture>,
    expected: CaptureKind,
) -> Option<ActiveUtteranceCapture> {
    if active.as_ref().is_some_and(|cap| cap.kind == expected) {
        active.take()
    } else {
        None
    }
}

#[cfg(test)]
#[test]
fn ptt_release_does_not_consume_vad_and_mode_off_disallows_both() {
    let mut active = Some(ActiveUtteranceCapture {
        kind: CaptureKind::HandsFreeVad,
        barge_in_triggered: false,
        started_at: Instant::now(),
        sherpa_stream: None,
        sherpa_batch_buf: Vec::new(),
        all_pcm_16k: Vec::new(),
        trailing_silence_ms: 0,
        voiced_ms: 0,
        elapsed_ms: 0,
    });
    assert!(take_capture_of_kind(&mut active, CaptureKind::PushToTalk).is_none());
    assert!(active.is_some());
    let mut vad = VadConfig::default();
    vad.voice_input_enabled = true;
    vad.hands_free_enabled = false;
    assert!(CaptureKind::PushToTalk.allowed(&vad));
    assert!(!CaptureKind::HandsFreeVad.allowed(&vad));
    vad.voice_input_enabled = false;
    assert!(!CaptureKind::PushToTalk.allowed(&vad));
}

struct ActiveUtteranceCapture {
    kind: CaptureKind,
    barge_in_triggered: bool,
    started_at: Instant,
    sherpa_stream: Option<SherpaStreamSession>,
    sherpa_batch_buf: Vec<i16>,
    all_pcm_16k: Vec<i16>,
    trailing_silence_ms: u64,
    voiced_ms: u64,
    elapsed_ms: u64,
}

impl ActiveUtteranceCapture {
    fn start(
        sherpa: &LocalSherpaSupervisor,
        asr_cfg: &AsrConfig,
        kind: CaptureKind,
        barge_in_triggered: bool,
    ) -> Self {
        let sess_id = format!("{}-{}", kind.as_str(), now_epoch_ms());
        // Open real-time Sherpa-ONNX streaming WebSocket whenever local Sherpa is available
        // so live partial subtitles appear even if Cloud STT is also configured for finalization!
        let sherpa_stream = sherpa.open_stream(asr_cfg, &sess_id).ok();
        Self {
            kind,
            barge_in_triggered,
            started_at: Instant::now(),
            sherpa_stream,
            sherpa_batch_buf: Vec::with_capacity(MIC_FRAME_SAMPLES_16K * SHERPA_PUSH_BATCH_FRAMES),
            all_pcm_16k: Vec::with_capacity(16_000 * 4),
            trailing_silence_ms: 0,
            voiced_ms: 60,
            elapsed_ms: 0,
        }
    }

    fn push_frame_20ms(&mut self, samples: &[i16]) -> Option<String> {
        self.all_pcm_16k.extend_from_slice(samples);
        if let Some(ref mut stream) = self.sherpa_stream {
            self.sherpa_batch_buf.extend_from_slice(samples);
            if self.sherpa_batch_buf.len() >= MIC_FRAME_SAMPLES_16K * SHERPA_PUSH_BATCH_FRAMES {
                let res = stream.push_pcm16(&self.sherpa_batch_buf);
                self.sherpa_batch_buf.clear();
                if let Ok(partial) = res {
                    return partial;
                }
            }
        }
        None
    }

    fn latest_partial_text(&self) -> String {
        self.sherpa_stream
            .as_ref()
            .map(|s| s.latest_partial().to_string())
            .unwrap_or_default()
    }

    fn finalize(
        mut self,
        engine: &VoiceEngine,
        asr_cfg: &AsrConfig,
    ) -> Result<(String, String, bool), String> {
        let route = asr_cfg.provider.trim().to_ascii_lowercase();
        let barged = self.barge_in_triggered;

        // If Cloud STT is explicitly selected (or configured in `auto` mode), try Cloud STT first
        if route == "cloud" || (route != "local" && asr_cfg.cloud_is_configured()) {
            match transcribe_cloud_openai(asr_cfg, &self.all_pcm_16k) {
                Ok((txt, eng)) => {
                    if let Some(s) = self.sherpa_stream.take() {
                        s.cancel();
                    }
                    return Ok((txt, eng, barged));
                }
                Err(e) if route == "cloud" => {
                    if let Some(s) = self.sherpa_stream.take() {
                        s.cancel();
                    }
                    return Err(e);
                }
                Err(e) => {
                    eprintln!(
                        "[mot-voiced] cloud STT failed on finalize ({e}), falling back to streaming Sherpa-ONNX"
                    );
                }
            }
        }

        if let Some(mut stream) = self.sherpa_stream.take() {
            if !self.sherpa_batch_buf.is_empty() {
                let _ = stream.push_pcm16(&self.sherpa_batch_buf);
                self.sherpa_batch_buf.clear();
            }
            let model_id = stream.model_id.clone();
            if let Ok(txt) = stream.finish() {
                return Ok((txt, format!("sherpa-onnx/{model_id}"), barged));
            }
        }

        // The cloud route was tried above. Do not retry it on the local fallback.
        let (txt, eng) =
            engine.transcribe_local_pcm(asr_cfg, &self.all_pcm_16k, self.kind.as_str(), false)?;
        Ok((txt, eng, barged))
    }

    fn cancel(mut self) {
        if let Some(s) = self.sherpa_stream.take() {
            s.cancel();
        }
    }
}

fn resolve_active_asr_label(
    cfg: &AsrConfig,
    telem: &LiveVoiceTelemetry,
    sherpa_discovered: bool,
) -> String {
    let p = cfg.provider.trim().to_ascii_lowercase();
    if p == "cloud" || (p != "local" && cfg.cloud_is_configured()) {
        format!("cloud-openai/{}", cfg.cloud_model)
    } else if telem.sherpa_ready || sherpa_discovered {
        format!(
            "local-sherpa/{}",
            telem
                .sherpa_model_id
                .as_deref()
                .unwrap_or("zipformer-zh-en-punct-int8-480ms")
        )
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
