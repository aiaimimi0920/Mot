use super::frames::Onset;
use super::*;

impl VoiceEngine {
    pub(super) fn run_pipeline_loop(self: Arc<Self>, rx: Receiver<PipelineMsg>) {
        let mut onset = Onset::default();
        let mut active_capture: Option<ActiveUtteranceCapture> = None;

        'pipeline: while !self.shutdown.load(Ordering::Acquire) {
            // Also expire a disconnected controller when there are no microphone frames.
            if active_capture.as_ref().is_some_and(|cap| {
                cap.kind == CaptureKind::PushToTalk
                    && cap.started_at.elapsed() >= Duration::from_secs(30)
            }) {
                let cap = active_capture.take().unwrap();
                let id = cap.capture_id.clone().expect("PTT capture has an owner");
                cap.cancel();
                self.expire_ptt(&id);
            }
            let msg = match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(m) => m,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };

            match msg {
                PipelineMsg::SyncMicActivation => {
                    // Coalesce queued updates against live consent; a stale "off" must
                    // not cancel a new utterance that arrived before this message.
                    let epoch = self.mic_epoch();
                    let cfg = self.current_config();
                    let vad_epoch = self.vad_epoch();
                    onset.sync(vad_epoch);
                    if active_capture.as_ref().is_some_and(|cap| {
                        !cap.kind.allowed(&cfg.vad)
                            || (cap.kind == CaptureKind::HandsFreeVad && cap.vad_epoch != vad_epoch)
                    }) {
                        if let Some(cap) = active_capture.take() {
                            cap.cancel();
                        }
                        self.clear_capture_telemetry();
                    }
                    if cfg.vad.voice_input_enabled {
                        if let Err(e) = self.ensure_microphone(epoch) {
                            if e != "hardware_mic_disabled_by_env" {
                                eprintln!("[mot-voiced] physical mic capture inactive ({e})");
                                self.input_failed(epoch, "mic_open_failed");
                            }
                        }
                    }
                }

                PipelineMsg::PttStart { barged, capture_id } => {
                    let cfg = self.current_config();
                    if !self.ptt_is_current(&capture_id)
                        || !CaptureKind::PushToTalk.allowed(&cfg.vad)
                        || active_capture
                            .as_ref()
                            .is_some_and(|cap| cap.kind == CaptureKind::PushToTalk)
                    {
                        continue;
                    }
                    if let Some(prev) = active_capture.take() {
                        prev.cancel();
                    }
                    let mut cap = ActiveUtteranceCapture::start(
                        &self,
                        &cfg.asr,
                        CaptureKind::PushToTalk,
                        barged,
                    );
                    cap.capture_id = Some(Arc::clone(&capture_id));
                    if !self.ptt_is_current(&capture_id) {
                        cap.cancel();
                        self.clear_capture_telemetry();
                        continue;
                    }
                    // Include last 160ms (8 frames) of pre-roll so early consonant right as V is pressed is preserved
                    for frame in onset.take_ptt(self.vad_epoch()) {
                        if !self.push_live_frame(&mut cap, &frame) {
                            cap.cancel();
                            self.clear_capture_telemetry();
                            continue 'pipeline;
                        }
                    }
                    let owner = self.ptt.lock().expect("PTT lock poisoned");
                    if !owner
                        .as_ref()
                        .is_some_and(|id| Arc::ptr_eq(id, &capture_id))
                    {
                        drop(owner);
                        cap.cancel();
                        self.clear_capture_telemetry();
                        continue;
                    }
                    if let Ok(mut t) = self.telemetry.lock() {
                        t.capturing = true;
                        t.capture_mode = "push_to_talk".to_string();
                        t.partial_text.clear();
                    }
                    self.emit_event(VoiceEvent {
                        seq: 0,
                        timestamp_ms: 0,
                        kind: "ptt_started".to_string(),
                        capture_id: Some(capture_id.to_string()),
                        text: None,
                        trigger_mode: Some("push_to_talk".to_string()),
                        engine: None,
                        barge_in: false,
                        latency_ms: None,
                        detail: None,
                    });
                    active_capture = Some(cap);
                }

                PipelineMsg::PttStop {
                    reply_tx,
                    #[cfg(test)]
                    enqueued,
                } => {
                    #[cfg(test)]
                    crate::perf::trace_ptt_phase("queue", enqueued);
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
                    let capture_id = cap.capture_id.clone().expect("PTT capture has an owner");
                    let cfg = self.current_config();
                    if !self.ptt_is_current(&capture_id) || !cap.kind.allowed(&cfg.vad) {
                        cap.cancel();
                        self.clear_capture_telemetry();
                        let _ = reply_tx.send(Ok(json!({"ok": true, "text": "", "empty": true})));
                        continue;
                    }
                    #[cfg(test)]
                    let decode_started = Instant::now();
                    let res = cap.finalize(&self, &cfg.asr);
                    #[cfg(test)]
                    crate::perf::trace_ptt_phase("finalize", decode_started);
                    let _ = reply_tx.send(self.settle_ptt(&capture_id, started, res));
                }

                PipelineMsg::PttCancel => {
                    if let Some(cap) =
                        take_capture_of_kind(&mut active_capture, CaptureKind::PushToTalk)
                    {
                        cap.cancel();
                        self.clear_capture_telemetry();
                    }
                }

                PipelineMsg::MicFrame {
                    mic_epoch,
                    vad_epoch,
                    frame,
                } => {
                    if mic_epoch != self.mic_epoch() {
                        continue;
                    }
                    self.process_one_mic_frame(
                        frame,
                        vad_epoch,
                        &mut onset,
                        &mut active_capture,
                        false,
                    );
                }

                PipelineMsg::InjectVadFrames {
                    vad_epoch,
                    frames,
                    force_barge_in,
                    reply_tx,
                } => {
                    if active_capture
                        .as_ref()
                        .is_some_and(|c| c.kind == CaptureKind::PushToTalk)
                    {
                        let _ = reply_tx.send(Err("ptt_busy".into()));
                        continue;
                    }
                    let seq_before = self.events.lock().map(|g| g.0).unwrap_or(0);
                    let started = Instant::now();
                    for frame in frames {
                        if vad_epoch != self.vad_epoch() {
                            break;
                        }
                        self.process_one_mic_frame(
                            frame,
                            vad_epoch,
                            &mut onset,
                            &mut active_capture,
                            force_barge_in,
                        );
                    }
                    // If still open at the end of injected frames, finalize cleanly
                    if active_capture
                        .as_ref()
                        .is_some_and(|cap| cap.vad_epoch == vad_epoch)
                    {
                        let cap = active_capture.take().expect("matching VAD capture");
                        let cfg = self.current_config();
                        self.finalize_vad(cap, &cfg.asr, started);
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

    pub(super) fn clear_capture_telemetry(&self) {
        if let Ok(mut t) = self.telemetry.lock() {
            t.capturing = false;
            t.capture_mode = "none".to_string();
            t.partial_text.clear();
        }
    }
}
