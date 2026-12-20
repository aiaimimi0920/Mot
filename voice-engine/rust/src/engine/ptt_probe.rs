//! Manual release-mode probe with paced WAVs through the real PTT pipeline.
//! Run with `MOT_PTT_PROBE_WAV_DIR` pointing to a local speech fixture directory.

use super::status_probe::STATUS_PROBE_TTL;
use super::*;

#[test]
#[ignore = "requires the local Sherpa worker, model and speech WAVs"]
fn paced_real_sherpa_release_to_final_event() {
    let wav_dir = PathBuf::from(std::env::var_os("MOT_PTT_PROBE_WAV_DIR").unwrap());
    let mut fixtures = fs::read_dir(wav_dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "wav"))
        .collect::<Vec<_>>();
    fixtures.sort();
    assert!(!fixtures.is_empty());
    let (tx, rx) = mpsc::channel();
    let mut cfg = VoiceServiceConfig::default();
    cfg.vad.voice_input_enabled = true;
    let engine = Arc::new(VoiceEngine::unstarted(None, cfg, tx));
    let pipeline = Arc::clone(&engine);
    let runner = std::thread::spawn(move || pipeline.run_pipeline_loop(rx));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let boot = Instant::now();
        engine.sherpa.warm_up_inference(None, None).unwrap();
        println!("ptt_warmup_ms={:.3}", ms_since(boot));
        for fixture in fixtures {
            let pcm = decode_wav_to_mono_16khz_pcm16(&fs::read(&fixture).unwrap()).unwrap();
            let (reply, event, reply_ms, event_ms) = play_and_release(&engine, &pcm);
            println!(
                "{} reply_ms={reply_ms:.2} event_ms={event_ms:.2} reply={reply} event_seq={}",
                fixture.file_name().unwrap().to_string_lossy(),
                event["seq"],
            );
        }
    }));
    engine.shutdown.store(true, Ordering::Release);
    runner.join().unwrap();
    if let Err(payload) = result {
        std::panic::resume_unwind(payload);
    }
}

fn play_and_release(engine: &VoiceEngine, pcm: &[i16]) -> (Value, Value, f64, f64) {
    let mut seq = engine.status_json(0)["latest_seq"].as_u64().unwrap();
    engine.ptt_start().unwrap();
    let start = Instant::now();
    let (started, _) = wait_for(engine, &mut seq, "ptt_started", start);
    let feed_at_ms = now_epoch_ms();
    crate::perf::first_partial::begin();
    feed_paced_pcm(engine, pcm);
    // Ensure an expired device-probe cache when the client asks for the final.
    // No fake probe or timing is injected; both versions re-enumerate real devices.
    engine.status_probe.lock().unwrap().as_mut().unwrap().at = Instant::now() - STATUS_PROBE_TTL;
    crate::perf::first_partial::release();
    let release = Instant::now();
    let ((reply, reply_ms), (event, event_ms)) = std::thread::scope(|scope| {
        let observer = scope.spawn(|| wait_for(engine, &mut seq, "asr_final", release));
        let reply = engine.ptt_stop().unwrap();
        let reply_ms = ms_since(release);
        ((reply, reply_ms), observer.join().unwrap())
    });
    assert!(reply["asr_engine"]
        .as_str()
        .unwrap()
        .starts_with("sherpa-onnx/"));
    assert!(!reply["text"].as_str().unwrap().is_empty());
    assert_eq!(reply["text"], event["text"]);
    assert_eq!(reply["event_seq"], event["seq"]);
    assert_eq!(event["trigger_mode"], "push_to_talk");
    // Read the event history after stop, rather than perturbing the capture thread
    // with an additional status poll or a log write per microphone frame.
    let events = engine.events.lock().unwrap();
    let start_seq = started["seq"].as_u64().unwrap();
    assert!(
        events.1.iter().any(|e| e.seq == start_seq),
        "probe history truncated"
    );
    let end_seq = event["seq"].as_u64().unwrap();
    let partials: Vec<_> = events
        .1
        .iter()
        .filter(|e| {
            e.seq > start_seq
                && e.seq < end_seq
                && e.kind == "asr_partial"
                && e.trigger_mode.as_deref() == Some("push_to_talk")
        })
        .map(|e| {
            (
                i128::from(e.timestamp_ms) - i128::from(feed_at_ms),
                e.text.as_deref().unwrap(),
            )
        })
        .collect();
    println!(
        "ptt_feedback={}",
        json!({
            "first_partial_ms": partials.first().map(|p| p.0),
            "first_partial_text": partials.first().map(|p| p.1),
            "partials": partials,
        })
    );
    crate::perf::first_partial::finish();
    (reply, event, reply_ms, event_ms)
}

pub(super) fn feed_paced_pcm(engine: &VoiceEngine, pcm: &[i16]) {
    let mut due = Instant::now();
    for samples in pcm.chunks(MIC_FRAME_SAMPLES_16K) {
        let mut samples = samples.to_vec();
        samples.resize(MIC_FRAME_SAMPLES_16K, 0);
        let (peak, rms) = compute_pcm16_peak_and_rms(&samples);
        engine
            .pipeline_tx
            .send(PipelineMsg::MicFrame {
                mic_epoch: engine.mic_epoch(),
                vad_epoch: engine.vad_epoch(),
                frame: MicFrame20ms {
                    samples_i16: samples,
                    peak,
                    rms,
                },
            })
            .unwrap();
        due += Duration::from_millis(20);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
    }
}

pub(super) fn wait_for(
    engine: &VoiceEngine,
    seq: &mut u64,
    kind: &str,
    start: Instant,
) -> (Value, f64) {
    while start.elapsed() < Duration::from_secs(15) {
        let status = engine.status_json_with_wait(*seq, 420);
        *seq = status["latest_seq"].as_u64().unwrap();
        if let Some(event) = status["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["kind"] == kind)
        {
            return (event.clone(), ms_since(start));
        }
    }
    panic!("no event of kind {kind}");
}

fn ms_since(at: Instant) -> f64 {
    at.elapsed().as_secs_f64() * 1000.0
}

#[test]
#[ignore = "requires an isolated real worker; press while the model is still loading"]
fn cold_press_during_worker_start() {
    let wav = include_bytes!("../../tests/fixtures/ptt-first-partial/frames-80.wav");
    let pcm = decode_wav_to_mono_16khz_pcm16(wav).unwrap();
    let (tx, rx) = mpsc::channel();
    let mut cfg = VoiceServiceConfig::default();
    cfg.vad.voice_input_enabled = true;
    let engine = Arc::new(VoiceEngine::unstarted(None, cfg, tx));
    let boot = Instant::now();
    engine.sherpa.ensure_started(None, None).unwrap();
    engine.start_sherpa_warmup(boot).unwrap();
    let pipeline = Arc::clone(&engine);
    let runner = std::thread::spawn(move || pipeline.run_pipeline_loop(rx));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut seq = 0;
        let press = Instant::now();
        engine.start_capture("cold").unwrap();
        let (start, started_ms) = wait_for(&engine, &mut seq, "ptt_started", press);
        assert_eq!(start["capture_id"], "cold");
        assert!(engine.sherpa_booting.load(Ordering::Acquire));
        feed_paced_pcm(&engine, &pcm);
        let still_loading = engine.sherpa_booting.load(Ordering::Acquire);
        let release = Instant::now();
        let reply = engine.stop_capture("cold").unwrap();
        let release_ms = ms_since(release);
        // A real utterance can finish before the concurrent silence probe has
        // published its boot report. Never charge that wait to the PTT reply.
        let report_deadline = Instant::now() + Duration::from_secs(5);
        while engine.sherpa_booting.load(Ordering::Acquire) {
            assert!(Instant::now() < report_deadline, "missing boot report");
            std::thread::sleep(Duration::from_millis(5));
        }
        let status = engine.status_json(0);
        assert_eq!(status["total_utterances"], 1);
        assert_eq!(status["sherpa_ready"], true);
        assert!(status["sherpa_warmup"]["elapsed_ms"].is_u64());
        assert!(status["sherpa_warmup"]["failure"].is_null());
        let events = status["events"].as_array().unwrap();
        let mut finals = events.iter().filter(|e| e["kind"] == "asr_final");
        let event = finals.next().unwrap();
        assert!(finals.next().is_none());
        assert_eq!(event["capture_id"], "cold");
        assert_eq!(reply["event_seq"], event["seq"]);
        assert_eq!(reply["text"], event["text"]);
        println!(
            "cold_press={}",
            json!({
                "started_ms": started_ms, "release_ms": release_ms,
                "warmup_ms": status["sherpa_warmup"]["elapsed_ms"],
                "boot_to_press_ms": press.duration_since(boot).as_secs_f64() * 1000.0,
                "loading_at_release": still_loading, "text": reply["text"],
                "engine": reply["asr_engine"],
                "partial": events.iter().any(|e| e["kind"] == "asr_partial")
            })
        );
    }));
    engine.shutdown.store(true, Ordering::Release);
    runner.join().unwrap();
    if let Err(payload) = result {
        std::panic::resume_unwind(payload);
    }
}

#[test]
#[ignore = "requires the pinned Sherpa bundle; deliberately pauses the fixture at mid-utterance"]
fn cold_ptt_resumes_real_preview_and_matches_warm_recording() {
    assert!(std::env::var_os("MOT_SHERPA_BUNDLE_DIR").is_some());
    let wav = include_bytes!("../../tests/fixtures/ptt-first-partial/frames-80.wav");
    let pcm = decode_wav_to_mono_16khz_pcm16(wav).unwrap();
    let mid = pcm.len() / (2 * MIC_FRAME_SAMPLES_16K) * MIC_FRAME_SAMPLES_16K;
    let (tx, rx) = mpsc::channel();
    let mut cfg = VoiceServiceConfig::default();
    cfg.vad.voice_input_enabled = true;
    let engine = Arc::new(VoiceEngine::unstarted(None, cfg, tx));
    engine.sherpa.ensure_started(None, None).unwrap();
    engine.sherpa_booting.store(true, Ordering::Release);
    let pipeline = Arc::clone(&engine);
    let runner = std::thread::spawn(move || pipeline.run_pipeline_loop(rx));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        std::thread::scope(|scope| {
            let boot = scope.spawn(|| {
                engine.sherpa.warm_up_inference(None, None).unwrap();
                engine.sherpa_booting.store(false, Ordering::Release);
            });
            let mut seq = 0;
            for id in ["cancel", "resume"] {
                let start = Instant::now();
                engine.start_capture(id).unwrap();
                let (event, elapsed) = wait_for(&engine, &mut seq, "ptt_started", start);
                assert_eq!(event["capture_id"], id);
                assert!(elapsed < 500.0);
                assert!(engine.sherpa_booting.load(Ordering::Acquire));
                println!("cold ptt_started {id} {elapsed:.2} ms");
                if id == "cancel" {
                    feed_paced_pcm(&engine, &pcm[..MIC_FRAME_SAMPLES_16K * 5]);
                    engine.cancel_capture(id).unwrap();
                }
            }
            feed_paced_pcm(&engine, &pcm[..mid]);
            assert!(engine.sherpa_booting.load(Ordering::Acquire));
            boot.join().unwrap();
            assert_eq!(engine.status_json(seq)["sherpa_ready"], true);
            feed_paced_pcm(&engine, &pcm[mid..]);
            let cold = engine.stop_capture("resume").unwrap();
            let state = engine.status_json(0);
            assert_eq!(state["total_utterances"], 1);
            let events = state["events"].as_array().unwrap();
            assert!(events
                .iter()
                .any(|e| e["kind"] == "asr_partial" && e["capture_id"] == "resume"));
            assert!(events
                .iter()
                .filter(|e| matches!(e["kind"].as_str(), Some("asr_partial" | "asr_final")))
                .all(|e| e["capture_id"] == "resume"));
            let (warm, _, _, _) = play_and_release(&engine, &pcm);
            assert_eq!(cold["text"], warm["text"]);
            assert_eq!(cold["asr_engine"], warm["asr_engine"]);
            println!("cold and warm: {}", cold["text"]);
        });
    }));
    engine.shutdown.store(true, Ordering::Release);
    runner.join().unwrap();
    if let Err(payload) = result {
        std::panic::resume_unwind(payload);
    }
}
