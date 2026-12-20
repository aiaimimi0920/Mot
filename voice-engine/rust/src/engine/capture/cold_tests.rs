use super::*;
use crate::engine::VoiceServiceConfig;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value;
use std::{net::TcpListener, sync::mpsc, time::Duration};
use tungstenite::Message;

#[test]
fn cold_ptt_replays_prefix_once_and_honors_same_id_cancel_before_upload() {
    for revoked in [false, true] {
        let mut cfg = VoiceServiceConfig::default();
        cfg.vad.voice_input_enabled = true;
        let (tx, _rx) = mpsc::channel();
        let engine = std::sync::Arc::new(VoiceEngine::unstarted(None, cfg.clone(), tx));
        engine.sherpa_booting.store(true, Ordering::Release);
        engine.start_capture("first").unwrap();
        let mut cap =
            ActiveUtteranceCapture::start(&engine, &cfg.asr, CaptureKind::PushToTalk, false);
        cap.capture_id = engine.ptt.lock().unwrap().clone();
        assert!(cap.deferred && cap.sherpa_stream.is_none());
        for i in 1..=9 {
            assert!(engine.push_live_frame(&mut cap, &[i; MIC_FRAME_SAMPLES_16K]));
        }
        assert!(cap.sherpa_batch_buf.is_empty());
        assert_eq!(cap.all_pcm_16k.len(), 9 * MIC_FRAME_SAMPLES_16K);

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            tcp.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut ws = tungstenite::accept(tcp).unwrap();
            let read = |ws: &mut tungstenite::WebSocket<std::net::TcpStream>| -> Value {
                serde_json::from_str(&ws.read().unwrap().into_text().unwrap()).unwrap()
            };
            assert_eq!(read(&mut ws)["type"], "start");
            ws.send(Message::Text(r#"{"type":"ready"}"#.into()))
                .unwrap();
            if revoked {
                assert_eq!(read(&mut ws)["type"], "cancel");
                return;
            }
            // Two prefix packets, one straddling the attach, one remainder, one tail.
            let mut actual = Vec::new();
            for (seq, len) in [1280, 1280, 1280, 320, 5760].into_iter().enumerate() {
                let frame = read(&mut ws);
                assert_eq!(frame["sequence"], seq);
                let data = STANDARD
                    .decode(frame["pcm_base64"].as_str().unwrap())
                    .unwrap();
                assert_eq!(data.len(), len * 2);
                actual.extend(
                    data.chunks_exact(2)
                        .map(|b| i16::from_le_bytes([b[0], b[1]])),
                );
            }
            let mut expected: Vec<i16> =
                (1..=13).flat_map(|i| [i; MIC_FRAME_SAMPLES_16K]).collect();
            expected.resize(expected.len() + 5760, 0);
            assert_eq!(actual, expected);
            assert_eq!(read(&mut ws)["type"], "stop");
            ws.send(Message::Text(r#"{"type":"final","text":"收到"}"#.into()))
                .unwrap();
        });
        let stream = SherpaStreamSession::connect(port, "cold", "fixture").unwrap();
        if revoked {
            engine.cancel_capture("first").unwrap();
            engine.start_capture("first").unwrap();
            assert_eq!(
                cap.attach(&engine, stream).unwrap_err(),
                "sherpa_capture_canceled"
            );
            assert!(cap.sherpa_batch_buf.is_empty());
        } else {
            cap.deferred = false;
            cap.attach(&engine, stream).unwrap();
            assert_eq!(cap.sherpa_batch_buf, [9; MIC_FRAME_SAMPLES_16K]);
            for i in 10..=13 {
                assert!(engine.push_live_frame(&mut cap, &[i; MIC_FRAME_SAMPLES_16K]));
            }
            assert_eq!(cap.finalize(&engine, &cfg.asr).unwrap().0, "收到");
        }
        server.join().unwrap();
    }
}

#[test]
fn rearming_vad_during_boot_discards_the_backlog_before_preview() {
    let (tx, _rx) = mpsc::channel();
    let engine = Arc::new(VoiceEngine::unstarted(
        None,
        VoiceServiceConfig::default(),
        tx,
    ));
    engine.sherpa_booting.store(true, Ordering::Release);
    engine
        .update_mode(&serde_json::json!({"mode":"dual"}))
        .unwrap();
    let mut cap = ActiveUtteranceCapture::start(
        &engine,
        &engine.current_config().asr,
        CaptureKind::HandsFreeVad,
        false,
    );
    cap.vad_epoch = engine.vad_epoch();
    assert!(engine.push_live_frame(&mut cap, &[1; MIC_FRAME_SAMPLES_16K]));
    for mode in ["off", "dual"] {
        engine
            .update_mode(&serde_json::json!({"mode":mode}))
            .unwrap();
    }
    engine.sherpa_booting.store(false, Ordering::Release);
    assert!(!cap.resume_preview(&engine));
    assert!(cap.sherpa_batch_buf.is_empty());
}
