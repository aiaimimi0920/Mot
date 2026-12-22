use super::*;

#[derive(Default)]
pub(super) struct Onset {
    epoch: u64,
    pre_roll: VecDeque<Vec<i16>>,
    speech: usize,
    barge: usize,
}

impl Onset {
    pub(super) fn sync(&mut self, epoch: u64) {
        if self.epoch != epoch {
            self.pre_roll.clear();
            self.speech = 0;
            self.barge = 0;
            self.epoch = epoch;
        }
    }

    pub(super) fn take_ptt(&mut self, epoch: u64) -> impl Iterator<Item = Vec<i16>> + '_ {
        self.sync(epoch);
        self.speech = 0;
        self.barge = 0;
        self.pre_roll.drain(..).rev().take(8).rev()
    }
}

#[cfg(test)]
#[path = "frame_endpoint_tests.rs"]
mod endpoint_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn speech(value: i16) -> MicFrame20ms {
        MicFrame20ms {
            samples_i16: vec![value; MIC_FRAME_SAMPLES_16K],
            peak: 0.4,
            rms: 0.3,
        }
    }

    #[test]
    fn ptt_history_and_delayed_frames_cannot_seed_hands_free_or_rearmed_vad() {
        let (tx, _rx) = mpsc::channel();
        let engine = Arc::new(VoiceEngine::unstarted(
            None,
            VoiceServiceConfig::default(),
            tx,
        ));
        let mut onset = Onset::default();
        let mut active = None;
        engine.update_mode(&json!({"mode":"ptt"})).unwrap();
        let ptt = engine.vad_epoch();
        for i in 1..=12 {
            engine.process_one_mic_frame(speech(i), ptt, &mut onset, &mut active, false);
        }
        assert_eq!(onset.pre_roll.len(), 12);
        assert_eq!(onset.speech, 0);
        engine.update_mode(&json!({"mode":"dual"})).unwrap();
        let first = engine.vad_epoch();
        assert_ne!(first, ptt);
        for _ in 0..4 {
            engine.process_one_mic_frame(speech(12), ptt, &mut onset, &mut active, false);
        }
        engine.process_one_mic_frame(speech(13), first, &mut onset, &mut active, false);
        assert_eq!(onset.pre_roll.len(), 1);
        assert_eq!(onset.pre_roll[0][0], 13);
        assert_eq!(onset.speech, 1);
        onset.barge = 4;
        engine.update_mode(&json!({"mode":"ptt"})).unwrap();
        engine.update_mode(&json!({"mode":"dual"})).unwrap();
        let fresh = engine.vad_epoch();
        assert!(!engine.publish_vad_start(first, true));
        engine.process_one_mic_frame(speech(14), first, &mut onset, &mut active, false);
        engine.process_one_mic_frame(speech(15), fresh, &mut onset, &mut active, false);
        assert_eq!((onset.speech, onset.barge), (1, 0));
        assert_eq!(
            onset.take_ptt(fresh).collect::<Vec<_>>(),
            [speech(15).samples_i16]
        );
        assert!(active.is_none());
        assert!(engine
            .events
            .lock()
            .unwrap()
            .1
            .iter()
            .all(|e| e.kind == "mode_changed"));
    }

    #[test]
    fn same_consent_preserves_ptt_pre_roll_in_order_but_off_discards_it() {
        let (tx, _rx) = mpsc::channel();
        let engine = Arc::new(VoiceEngine::unstarted(
            None,
            VoiceServiceConfig::default(),
            tx,
        ));
        let mut onset = Onset::default();
        engine.update_mode(&json!({"mode":"ptt"})).unwrap();
        let epoch = engine.vad_epoch();
        for i in 1..=20 {
            engine.process_one_mic_frame(speech(i), epoch, &mut onset, &mut None, false);
        }
        engine.update_mode(&json!({"tts_enabled":false})).unwrap();
        assert_eq!(engine.vad_epoch(), epoch);
        assert_eq!(
            onset.take_ptt(epoch).map(|p| p[0]).collect::<Vec<_>>(),
            (13..=20).collect::<Vec<_>>()
        );
        assert!(onset.pre_roll.is_empty());
        engine.process_one_mic_frame(speech(21), epoch, &mut onset, &mut None, false);
        engine.update_mode(&json!({"mode":"off"})).unwrap();
        engine.update_mode(&json!({"mode":"ptt"})).unwrap();
        assert_eq!(onset.take_ptt(engine.vad_epoch()).count(), 0);
    }
}

impl VoiceEngine {
    pub(super) fn process_one_mic_frame(
        self: &Arc<Self>,
        frame: MicFrame20ms,
        vad_epoch: u64,
        onset: &mut Onset,
        active_capture: &mut Option<ActiveUtteranceCapture>,
        force_barge_allowance: bool,
    ) {
        // The 20 ms path needs only scalar VAD settings. Copy ASR configuration
        // at capture boundaries, never the TTS settings or keys on every frame.
        let vad = {
            let guard = self.config.read().expect("voice config lock poisoned");
            if !guard.vad.voice_input_enabled || vad_epoch != self.vad_epoch() {
                return;
            }
            let mut t = self.telemetry.lock().expect("telemetry lock poisoned");
            t.mic_peak = frame.peak.max(t.mic_peak * 0.72);
            t.mic_rms = frame.rms.max(t.mic_rms * 0.72);
            guard.vad.clone()
        };
        onset.sync(vad_epoch);
        let Onset {
            pre_roll,
            speech: consecutive_speech_frames,
            barge: consecutive_barge_frames,
            ..
        } = onset;

        if active_capture.as_ref().is_some_and(|cap| {
            !cap.kind.allowed(&vad)
                || (cap.kind == CaptureKind::HandsFreeVad && cap.vad_epoch != vad_epoch)
        }) {
            if let Some(cap) = active_capture.take() {
                cap.cancel();
            }
            self.clear_capture_telemetry();
            pre_roll.clear();
        }
        // Case 1: Already capturing an active utterance (either Push-to-Talk or Hands-Free VAD)
        if let Some(mut cap) = active_capture.take() {
            if !self.push_live_frame(&mut cap, &frame.samples_i16) {
                cap.cancel();
                self.clear_capture_telemetry();
                return;
            }

            if cap.kind == CaptureKind::PushToTalk {
                if cap.all_pcm_16k.len() >= MAX_UTTERANCE_SAMPLES_16K {
                    // A missing release (crash, lost focus, lost client) is not consent to send.
                    let id = cap.capture_id.clone().expect("PTT capture has an owner");
                    cap.cancel();
                    self.expire_ptt(&id);
                } else {
                    *active_capture = Some(cap);
                }
                return;
            }

            // Hands-Free Auto-VAD endpointing using `segmenter.rs` (`evaluate_segment_readiness`)
            let is_voice_frame = frame.rms >= vad.speech_rms_threshold * 0.75;
            if is_voice_frame {
                cap.trailing_silence_ms = 0;
                cap.voiced_ms += 20;
            } else {
                cap.trailing_silence_ms += 20;
            }
            cap.elapsed_ms += 20;

            let seg_cfg = SegmenterConfig {
                punctuation_pause_ms: vad.punctuation_commit_ms,
                soft_pause_ms: vad.silence_commit_ms,
                min_soft_chars: 1,
                max_segment_ms: 14_000,
                max_pending_chars: 110,
            };
            let current_partial = cap.latest_partial_text();
            let readiness = evaluate_segment_readiness(
                current_partial,
                cap.trailing_silence_ms,
                cap.elapsed_ms,
                &seg_cfg,
            );
            // Give borderline bursts (140–160 ms) the full preview grace
            // period, but never join them to a later utterance or lower the
            // threshold for sending audio without a transcript.
            let energy_endpoint = current_partial.is_empty()
                && cap.voiced_ms >= 140
                && cap.trailing_silence_ms >= vad.silence_commit_ms.saturating_add(160);
            let short_noise =
                current_partial.is_empty() && cap.voiced_ms < 140 && cap.trailing_silence_ms >= 480;
            if short_noise || (energy_endpoint && cap.voiced_ms < 180) {
                cap.cancel();
                self.clear_capture_telemetry();
                return;
            }

            if readiness != SegmentReadiness::Hold
                || energy_endpoint
                || cap.all_pcm_16k.len() >= MAX_UTTERANCE_SAMPLES_16K
            {
                let started = cap.started_at;
                // finalize_vad rechecks the capture epoch after this snapshot.
                let asr = self
                    .config
                    .read()
                    .expect("voice config lock poisoned")
                    .asr
                    .clone();
                self.finalize_vad(cap, &asr, started);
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

        if !vad.hands_free_enabled {
            *consecutive_speech_frames = 0;
            *consecutive_barge_frames = 0;
            return;
        }

        let tts_active_or_tail =
            self.speaker.is_speaking() || self.speaker.ms_since_last_speech() < 220;

        if tts_active_or_tail {
            *consecutive_speech_frames = 0;
            if !vad.barge_in_enabled && !force_barge_allowance {
                *consecutive_barge_frames = 0;
                return;
            }
            let barge_thresh = vad
                .barge_in_rms_threshold
                .max(vad.speech_rms_threshold * 2.4);
            if frame.rms >= barge_thresh {
                *consecutive_barge_frames += 1;
            } else {
                *consecutive_barge_frames = consecutive_barge_frames.saturating_sub(1);
            }
            if *consecutive_barge_frames < 5 {
                return;
            }
            *consecutive_barge_frames = 0;
        } else {
            *consecutive_barge_frames = 0;
            if frame.rms >= vad.speech_rms_threshold {
                *consecutive_speech_frames += 1;
            } else {
                *consecutive_speech_frames = 0;
            }
            if *consecutive_speech_frames < 3 {
                return;
            }
            *consecutive_speech_frames = 0;
        }

        let (barged, asr) = {
            let guard = self.config.read().expect("voice config lock poisoned");
            if self.vad_epoch() != vad_epoch {
                return;
            }
            let interrupted = tts_active_or_tail && self.speaker.stop_immediately();
            if interrupted {
                self.record_barge_in("hands_free_barge_in");
            }
            (interrupted, guard.asr.clone())
        };
        let mut cap = ActiveUtteranceCapture::start(self, &asr, CaptureKind::HandsFreeVad, barged);
        cap.vad_epoch = vad_epoch;
        for pr in pre_roll.drain(..) {
            if !self.push_live_frame(&mut cap, &pr) {
                cap.cancel();
                self.clear_capture_telemetry();
                return;
            }
        }
        if self.publish_vad_start(vad_epoch, barged) {
            *active_capture = Some(cap);
        } else {
            cap.cancel();
            self.clear_capture_telemetry();
        }
    }

    fn publish_vad_start(&self, epoch: u64, barged: bool) -> bool {
        let guard = self.config.read().expect("voice config lock poisoned");
        if epoch != self.vad_epoch() || !CaptureKind::HandsFreeVad.allowed(&guard.vad) {
            return false;
        }
        {
            let mut t = self.telemetry.lock().expect("telemetry lock poisoned");
            t.capturing = true;
            t.capture_mode = "hands_free_vad".to_string();
            t.partial_text.clear();
        }
        self.emit_event(VoiceEvent {
            seq: 0,
            timestamp_ms: 0,
            kind: "vad_started".to_string(),
            capture_id: None,
            text: None,
            trigger_mode: Some("hands_free_vad".to_string()),
            engine: None,
            barge_in: barged,
            latency_ms: None,
            detail: None,
        });
        true
    }

    // Opening the stream and polling it can each outlive consent. Lock only
    // around publication, never around a blocking worker or a network request.
    pub(super) fn push_live_frame(&self, cap: &mut ActiveUtteranceCapture, pcm: &[i16]) -> bool {
        if cap.kind == CaptureKind::HandsFreeVad && cap.vad_epoch != self.vad_epoch() {
            return false;
        }
        if !cap.resume_preview(self) {
            return false;
        }
        let Some(partial) = cap.push_frame_20ms(pcm) else {
            return true;
        };
        if let Some(id) = cap.capture_id.as_ref() {
            let owner = self.ptt.lock().expect("PTT lock poisoned");
            if !owner
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, id))
            {
                return false;
            }
            self.update_partial_subtitle(&partial, cap.kind.as_str(), Some(id));
        } else {
            let guard = self.config.read().expect("voice config lock poisoned");
            if cap.vad_epoch != self.vad_epoch() || !cap.kind.allowed(&guard.vad) {
                return false;
            }
            self.update_partial_subtitle(&partial, cap.kind.as_str(), None);
        }
        true
    }
}
