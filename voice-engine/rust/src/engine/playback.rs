use super::*;

impl VoiceEngine {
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

    pub(super) fn record_barge_in(&self, reason: &str) {
        self.record_scoped_barge_in(reason, None);
    }

    pub(super) fn record_scoped_barge_in(&self, reason: &str, capture_id: Option<&str>) {
        if let Ok(mut t) = self.telemetry.lock() {
            t.total_barge_ins += 1;
        }
        self.emit_event(VoiceEvent {
            seq: 0,
            timestamp_ms: 0,
            kind: "barge_in".to_string(),
            capture_id: capture_id.map(str::to_owned),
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
        // Bind the entire reply and its playback generation to one destination.
        // A configuration writer invalidates old generations under the same lock.
        let cfg = self.config.read().map_err(|_| "voice_config_unavailable")?;
        if !cfg.tts.enabled {
            return Ok(json!({
                "ok": true,
                "skipped": true,
                "reason": "tts_disabled",
            }));
        }
        let clean_joined = sanitize_for_speech(raw_text);
        let clauses = split_sanitized_tts_clauses(&clean_joined, !cfg.tts.cloud_first());
        if clauses.is_empty() {
            return Ok(json!({
                "ok": true,
                "skipped": true,
                "reason": "non_verbal_symbol_only",
            }));
        }
        let play_gen = if interrupt {
            self.speaker.next_generation()
        } else {
            self.speaker.current_generation()
        };
        let tts = cfg.tts.clone();
        drop(cfg);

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
                    eng.play_tts_clauses(
                        scope,
                        &clauses_for_worker,
                        &clean_for_event,
                        play_gen,
                        &tts,
                    );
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
        tts: &'a TtsConfig,
    ) {
        let started_at = Instant::now();
        let mut last_engine = None;
        let mut output = self.speaker.reply_output(play_gen);
        let current =
            move || self.speaker.current_generation() == play_gen && !self.speaker.is_muted();
        let synthesize =
            move |clause: &str| current().then(|| self.local_tts.synthesize_wav(tts, clause));
        let prefetch = |clause: &'a str| {
            let (tx, rx) = mpsc::sync_channel(1);
            std::thread::Builder::new()
                .name("mot-voiced-tts-lookahead".to_string())
                .spawn_scoped(scope, move || {
                    let _ = tx.send(synthesize(clause));
                })
                .ok()
                .map(|_| rx)
        };
        // The first network request can also stall. Let cancellation retire
        // the speaking guard before the scoped thread joins its HTTP request.
        let mut lookahead = if tts.cloud_first() && current() {
            clauses.first().and_then(|clause| prefetch(clause))
        } else {
            None
        };
        let emit = |kind: &str, engine, detail| {
            self.emit_event(VoiceEvent {
                capture_id: None,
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
            } else if index == 0 {
                current().then(|| {
                    self.local_tts
                        .synthesize_wav_on_local_miss(tts, clause, || {
                            output.prepare_on_windows(scope);
                        })
                })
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
            let padding =
                crate::audio_io::ClausePadding::for_tts(&engine, index + 1 == clauses.len());
            last_engine = Some(engine);

            if let Some(next) = clauses.get(index + 1).filter(|_| current()) {
                // At most one future clause is in flight. If a thread cannot be
                // started, the next iteration synthesizes on the playback worker.
                lookahead = prefetch(next);
            }
            match output.play_clause(&wav_bytes, padding) {
                Ok(true) => {}
                Ok(false) => {
                    emit("tts_interrupted", last_engine, None);
                    return;
                }
                Err(e) => {
                    eprintln!("[mot-voiced] speaker play error: {e}");
                    emit(
                        "error",
                        last_engine,
                        Some(format!("tts_playback_error: {e}")),
                    );
                    return;
                }
            }
        }
        if last_engine.is_some() {
            match output.finish() {
                Ok(true) => emit("tts_finished", last_engine, None),
                Ok(false) => emit("tts_interrupted", last_engine, None),
                Err(e) => {
                    eprintln!("[mot-voiced] speaker drain error: {e}");
                    emit(
                        "error",
                        last_engine,
                        Some(format!("tts_playback_error: {e}")),
                    );
                }
            }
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
        let (duration_ms, sample_rate_hz) = wav_duration_and_rate(&wav_bytes)?;
        Ok(json!({
            "ok": true,
            "text": clean,
            "engine": engine_tag,
            "synth_latency_ms": started.elapsed().as_millis() as u64,
            "duration_ms": duration_ms,
            "sample_rate_hz": sample_rate_hz,
            "wav_bytes_len": wav_bytes.len(),
            "wav_base64": BASE64_STANDARD.encode(&wav_bytes),
        }))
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
