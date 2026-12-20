use super::*;

impl VoiceEngine {
    /// Feeds real `.wav` audio (from file path or `wav_base64`) through either the Push-to-Talk
    /// or Hands-Free Auto-VAD (+ Barge-In) + real ASR pipeline for deterministic acoustic E2E testing!
    pub fn inject_wav(&self, req: &Value) -> Result<Value, String> {
        // Never re-label a batch (or its unread tail) after a consent change.
        let vad_epoch = self.vad_epoch();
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
                    vad_epoch,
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
            None,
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
        if asr_cfg.cloud_first() {
            match transcribe_cloud_openai(asr_cfg, pcm_16k) {
                Ok(res) => return Ok(res),
                Err(e) if asr_cfg.provider.trim().eq_ignore_ascii_case("cloud") => return Err(e),
                Err(e) => {
                    eprintln!(
                        "[mot-voiced] cloud STT failed ({e}), falling back to local Sherpa-ONNX"
                    );
                }
            }
        }
        self.transcribe_local_pcm(asr_cfg, pcm_16k, trigger_mode, emit_partials)
    }

    pub(super) fn transcribe_local_pcm(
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
                    self.update_partial_subtitle(partial, trigger_mode, None);
                }
            }) {
            Ok(result) => Ok(result),
            Err(error) => Self::local_asr_failure(asr_cfg, pcm_16k, error),
        }
    }

    pub(super) fn local_asr_failure(
        asr_cfg: &AsrConfig,
        pcm_16k: &[i16],
        error: String,
    ) -> Result<(String, String), String> {
        if asr_cfg.requires_sherpa() {
            return Err(error);
        }
        eprintln!("[mot-voiced] Sherpa-ONNX failed ({error}), falling back to Windows SAPI");
        transcribe_windows_sapi_fallback(pcm_16k)
    }

    pub(super) fn update_partial_subtitle(
        &self,
        partial: &str,
        trigger_mode: &str,
        capture_id: Option<&str>,
    ) {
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
            capture_id: capture_id.map(str::to_owned),
            text: Some(cleaned.to_string()),
            trigger_mode: Some(trigger_mode.to_string()),
            engine: None,
            barge_in: false,
            latency_ms: None,
            detail: None,
        });
    }

    pub(super) fn commit_final_utterance(
        &self,
        raw_text: &str,
        trigger_mode: &str,
        asr_engine: &str,
        barge_in: bool,
        latency_ms: u64,
        capture_id: Option<&str>,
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
                eprintln!("[mot-voiced] suppressed speaker acoustic self-echo");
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
            capture_id: capture_id.map(str::to_owned),
            text: Some(cleaned),
            trigger_mode: Some(trigger_mode.to_string()),
            engine: Some(asr_engine.to_string()),
            barge_in,
            latency_ms: Some(latency_ms),
            detail: None,
        }))
    }
}
