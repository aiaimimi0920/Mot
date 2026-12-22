//! Synthetic frames only. A missing cloud URL makes an unexpected finalization
//! observable as an error without using a device, local model or network.
use super::*;

fn engine(pause_ms: u64) -> Arc<VoiceEngine> {
    let mut cfg = VoiceServiceConfig::default();
    cfg.asr.provider = "cloud".into();
    cfg.vad.voice_input_enabled = true;
    cfg.vad.hands_free_enabled = true;
    cfg.vad.silence_commit_ms = pause_ms;
    let (tx, _rx) = mpsc::channel();
    Arc::new(VoiceEngine::unstarted(None, cfg, tx))
}

fn frame(voiced: bool) -> MicFrame20ms {
    let level = if voiced { 0.25 } else { 0.0 };
    MicFrame20ms {
        samples_i16: vec![if voiced { 8192 } else { 0 }; MIC_FRAME_SAMPLES_16K],
        peak: level,
        rms: level,
    }
}

#[test]
fn empty_preview_has_a_bounded_endpoint_and_keeps_the_energy_gate() {
    for (speech_frames, pause, silence_frames, final_attempt) in [
        (6, 540, 24, false),
        (6, 220, 24, false),
        (7, 540, 35, false),
        (8, 540, 35, false),
        (9, 540, 35, true),
        (8, 900, 53, false),
        (7, 220, 19, false),
    ] {
        let engine = engine(pause);
        let mut onset = Onset::default();
        let mut active = None;
        let mut feed = |voiced| {
            engine.process_one_mic_frame(
                frame(voiced),
                engine.vad_epoch(),
                &mut onset,
                &mut active,
                false,
            );
            active.as_ref().map(|cap| cap.voiced_ms)
        };
        for _ in 0..speech_frames {
            feed(true);
        }
        for _ in 1..silence_frames {
            assert_eq!(feed(false), Some(20 * speech_frames));
        }
        assert_eq!(feed(false), None, "{speech_frames} frames, pause={pause}");
        assert!(!engine.telemetry.lock().unwrap().capturing);
        assert_eq!(
            engine
                .events
                .lock()
                .unwrap()
                .1
                .iter()
                .any(|ev| ev.detail.as_deref() == Some("vad_finalize_failed")),
            final_attempt
        );
        assert_eq!(feed(true), None);
        assert_eq!(feed(true), None);
        assert_eq!(feed(true), Some(60));
    }
}

#[test]
fn speech_resuming_during_the_grace_period_counts_toward_the_same_utterance() {
    let engine = engine(540);
    let mut onset = Onset::default();
    let mut active = None;
    for i in 0..43 {
        let voiced = i < 7 || i >= 41;
        engine.process_one_mic_frame(
            frame(voiced),
            engine.vad_epoch(),
            &mut onset,
            &mut active,
            false,
        );
    }
    let cap = active.unwrap();
    assert_eq!((cap.voiced_ms, cap.trailing_silence_ms), (180, 0));
    assert_eq!(engine.events.lock().unwrap().1.len(), 1);
    cap.cancel();
}

#[test]
#[ignore = "manual paired release benchmark"]
fn perf_idle_mic_frame() {
    let engine = engine(540);
    let mut onset = Onset::default();
    let mut active = None;
    let epoch = engine.vad_epoch();
    crate::perf::measure("idle-mic", 100_000, || {
        engine.process_one_mic_frame(frame(false), epoch, &mut onset, &mut active, false);
    });
    assert_eq!(onset.pre_roll.len(), PRE_ROLL_FRAMES_20MS);
    assert!(active.is_none());
}
