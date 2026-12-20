//! Opt-in rendered testbed probe. No hardware microphone or real Hub is started.
use super::ptt_probe::{feed_paced_pcm, wait_for};
use super::*;
use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, Command};

type StopTiming = (u64, u64, Duration, f64); // sequence, HTTP ingress, route duration, HTTP write

#[test]
#[ignore = "requires a windowed MiDot/Godot, Sherpa and local speech WAV fixtures"]
fn rendered_testbed_release_to_subtitle() {
    let wav_dir = env_path("MOT_PTT_PROBE_WAV_DIR");
    let mut fixtures: Vec<_> = fs::read_dir(wav_dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "wav"))
        .collect();
    fixtures.sort();
    assert!(!fixtures.is_empty(), "no WAV fixtures");
    let scratch = env_path("MOT_PTT_UI_SCRATCH").join(format!("ptt-ui-{}", std::process::id()));
    fs::create_dir(&scratch).unwrap();
    println!("MOT_PTT_UI_ARTIFACTS {}", scratch.display());

    let mut cfg = VoiceServiceConfig::default();
    cfg.vad.voice_input_enabled = true;
    cfg.tts.enabled = false;
    cfg.asr.provider = "local".to_string();
    let (tx, rx) = mpsc::channel();
    let engine = Arc::new(VoiceEngine::unstarted(None, cfg, tx));
    engine.sherpa.warm_up_inference(None, None).unwrap();
    assert_eq!(engine.status_json(0)["mic_hw_active"], false);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let pipeline = Arc::clone(&engine);
    // Deliberately do not send SyncMicActivation: this probe only consumes WAV frames.
    let runner = std::thread::spawn(move || pipeline.run_pipeline_loop(rx));
    let http = Arc::clone(&engine);
    let (stop_tx, stop_rx) = mpsc::channel();
    let server = std::thread::spawn(move || {
        std::thread::scope(|scope| {
            while !http.shutdown.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        // Winsock inherits the listener's nonblocking mode. The production
                        // HTTP reader expects blocking I/O with its own read deadline.
                        stream.set_nonblocking(false).unwrap();
                        let engine = &http;
                        let timings = &stop_tx;
                        scope.spawn(move || {
                            crate::http::serve_ptt_ui_probe_connection(
                                stream,
                                engine,
                                |seq, arrived_ms, duration, written_ms| {
                                    let _ = timings.send((seq, arrived_ms, duration, written_ms));
                                },
                            );
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(e) => panic!("probe HTTP accept: {e}"),
                }
            }
        })
    });

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_client(&engine, &url, &scratch, &fixtures, stop_rx);
    }));
    engine.shutdown.store(true, Ordering::Release);
    runner.join().unwrap();
    server.join().unwrap();
    if let Err(payload) = result {
        std::panic::resume_unwind(payload);
    }
}

fn run_client(
    engine: &VoiceEngine,
    url: &str,
    scratch: &Path,
    fixtures: &[PathBuf],
    stop_rx: Receiver<StopTiming>,
) {
    let mut seq = engine.status_json(0)["latest_seq"].as_u64().unwrap();
    let mut cmd = Command::new(env_path("MOT_PTT_UI_GODOT"));
    if let Ok(fps) = std::env::var("MOT_PTT_UI_MAX_FPS") {
        let fps = fps
            .parse::<std::num::NonZeroU16>()
            .expect("MOT_PTT_UI_MAX_FPS must be a positive frame cap");
        cmd.args(["--disable-vsync", "--max-fps", &fps.to_string()]);
    }
    let mut game = TestbedChild(
        cmd.arg("--path")
            .arg(env_path("MOT_PTT_UI_PROJECT"))
            .args(["--resolution", "1200x800", "--log-file"])
            .arg(scratch.join("game.log"))
            .args(["--script", "res://tests/ptt_subtitle_probe.gd"])
            .env("G2A_HUB_RUNTIME_FILE", scratch.join("unused-runtime.json"))
            .env("MOT_ORIGIN_URL", url)
            .env("MOT_VOICE_URL", url)
            .env("MOT_VOICE_TOKEN", crate::http::UI_PROBE_TOKEN)
            .env_remove("MOT_VOICE_ADMIN_TOKEN")
            .env("MOT_SKIP_AUTOSIZE", "1")
            .env("MOT_SLOT_ID", "ptt-subtitle-probe")
            .env_remove("MOT_SCENE_ID")
            .env("MOT_PTT_UI_DIR", scratch)
            .env("MOT_PTT_UI_SAMPLES", fixtures.len().to_string())
            .spawn()
            .unwrap(),
    );

    let mut finals = Vec::new();
    for (i, fixture) in fixtures.iter().enumerate() {
        let pcm = decode_wav_to_mono_16khz_pcm16(&fs::read(fixture).unwrap()).unwrap();
        wait_for(engine, &mut seq, "ptt_started", Instant::now());
        feed_paced_pcm(engine, &pcm);
        fs::write(scratch.join(format!("release-{i}")), []).unwrap();
        let (event, _) = wait_for(engine, &mut seq, "asr_final", Instant::now());
        assert_eq!(event["trigger_mode"], "push_to_talk");
        assert!(event["engine"]
            .as_str()
            .unwrap()
            .starts_with("sherpa-onnx/"));
        finals.push(event);
    }

    let deadline = Instant::now() + Duration::from_secs(15);
    let status = loop {
        if let Some(status) = game.0.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "testbed did not finish");
        std::thread::sleep(Duration::from_millis(25));
    };
    assert!(status.success(), "testbed exited {status}; see game.log");
    let mut samples: Vec<Value> =
        serde_json::from_slice(&fs::read(scratch.join("samples.json")).unwrap()).unwrap();
    assert_eq!(samples.len(), finals.len());
    for ((sample, event), fixture) in samples.iter_mut().zip(finals).zip(fixtures) {
        assert_eq!(sample["seq"].as_f64(), event["seq"].as_f64());
        assert_eq!(sample["text"], event["text"]);
        assert_eq!(sample["engine"], event["engine"]);
        assert_eq!(
            sample["final_epoch_ms"].as_f64(),
            event["timestamp_ms"].as_f64()
        );
        let (seq, arrived_ms, duration, written_ms) =
            stop_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(Some(seq), event["seq"].as_u64());
        let arrival = arrived_ms as f64;
        let release = sample["release_epoch_ms"].as_f64().unwrap();
        let final_at = event["timestamp_ms"].as_f64().unwrap();
        sample["release_to_http_ms"] = json!(arrival - release);
        sample["send_to_http_ms"] = json!(arrival - sample["send_epoch_ms"].as_f64().unwrap());
        sample["http_to_final_ms"] = json!(final_at - arrival);
        sample["release_to_final_ms"] = json!(final_at - release);
        sample["http_route_ms"] = json!(duration.as_secs_f64() * 1000.0);
        let signal = sample["signal_epoch_ms"].as_f64().unwrap();
        sample["final_to_signal_ms"] = json!(signal - final_at);
        sample["final_to_http_write_ms"] = json!(written_ms - final_at);
        if sample["path"] == "stop_reply" {
            let reply = sample["reply_epoch_ms"].as_f64().unwrap();
            assert!(reply > 0.0, "missing PTT reply callback timing");
            sample["http_write_to_reply_ms"] = json!(reply - written_ms);
            let last_wait = sample["last_wait_epoch_ms"].as_f64().unwrap();
            if last_wait > 0.0 {
                sample["last_wait_to_http_write_ms"] = json!(written_ms - last_wait);
            }
        }
        println!(
            "MOT_PTT_UI_SAMPLE file={} {sample}",
            fixture.file_name().unwrap().to_string_lossy()
        );
    }
    fs::write(
        scratch.join("timings.json"),
        serde_json::to_vec_pretty(&samples).unwrap(),
    )
    .unwrap();
}

fn env_path(name: &str) -> PathBuf {
    std::env::var_os(name)
        .unwrap_or_else(|| panic!("set {name} to run the probe"))
        .into()
}

struct TestbedChild(Child);

impl Drop for TestbedChild {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}
