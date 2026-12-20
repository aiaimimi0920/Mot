use super::*;

fn listening() -> (Arc<VoiceEngine>, Receiver<PipelineMsg>) {
    let mut cfg = VoiceServiceConfig::default();
    cfg.vad.voice_input_enabled = true;
    cfg.vad.hands_free_enabled = true;
    cfg.asr.provider = "local".into();
    cfg.asr.cloud_base_url = "https://old.test/v1".into();
    cfg.asr.cloud_api_key = "fixture".into();
    let (tx, rx) = mpsc::channel();
    (Arc::new(VoiceEngine::unstarted(None, cfg, tx)), rx)
}

#[test]
fn tts_destination_change_retires_only_the_affected_playback() {
    let (engine, _rx) = listening();
    engine.start_capture("current").unwrap();
    let old = engine.ptt.lock().unwrap().clone().unwrap();
    let epoch = engine.vad_epoch();
    let generation = || engine.speaker.current_generation();
    let initial = generation();
    engine
        .update_config(&json!({"tts":{
            "provider":"local", "cloud_base_url":"https://old.test/v1", "cloud_api_key":"fixture"
        }}))
        .unwrap();
    assert_eq!(initial, generation());
    for tts in [
        json!({"provider":"auto"}),
        json!({"cloud_model":"new-model"}),
        json!({"cloud_voice":"new-voice"}),
        json!({"cloud_api_key":"replacement"}),
        json!({"cloud_base_url":"https://next.test/v1","cloud_api_key":""}),
        json!({"provider":"local"}),
    ] {
        let before = generation();
        let patch = json!({"tts":tts});
        engine.update_config(&patch).unwrap();
        let after = generation();
        assert_ne!(before, after);
        engine.update_config(&patch).unwrap();
        engine
            .update_config(&json!({"tts":{"cloud_api_key":"__KEEP__","speed":1.2}}))
            .unwrap();
        assert_eq!(generation(), after);
        assert!(engine.ptt_is_current(&old));
        assert_eq!(engine.vad_epoch(), epoch);
        assert_eq!(engine.speaker.ms_since_last_speech(), u64::MAX);
    }
}

#[test]
fn invalid_routes_are_not_an_implicit_auto_grant_on_save_or_load() {
    let (engine, _rx) = listening();
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("invalid.json");
    for (section, field, value) in [
        ("asr", "provider", "locla"),
        ("tts", "provider", ""),
        ("asr", "cloud_api_style", "unknown"),
        ("asr", "cloud_model", "model\r\nfield"),
        ("tts", "cloud_api_key", "private\nvalue"),
    ] {
        let mut bad = serde_json::to_value(engine.current_config()).unwrap();
        bad[section][field] = json!(value);
        std::fs::write(&path, serde_json::to_vec(&bad).unwrap()).unwrap();
        let err = config::load(Some(&path)).unwrap_err();
        let mut patch = json!({});
        patch[section][field] = json!(value);
        assert_eq!(engine.update_config(&patch).unwrap_err(), err);
        assert!(!err.contains("private"));
    }
    assert_eq!(engine.current_config().asr.provider, "local");
}

#[test]
fn new_upload_without_an_explicit_grant_closes_input_and_expires_ptt() {
    let (engine, rx) = listening();
    engine.start_capture("old").unwrap();
    let old = engine.ptt.lock().unwrap().clone().unwrap();
    let mic = engine.mic_epoch();
    let vad = engine.vad_epoch();
    // Local mode ignores unused cloud settings. A TTS-only save also preserves consent.
    for patch in [
        json!({"asr":{"cloud_model":"custom"}}),
        json!({"tts":{"enabled":false}}),
        json!({"asr":{"cloud_api_key":"__KEEP__"}}),
    ] {
        assert_eq!(
            engine.update_config(&patch).unwrap()["interaction_mode"],
            "dual_active"
        );
        assert!(engine.ptt_is_current(&old));
        assert_eq!(engine.vad_epoch(), vad);
    }
    let status = engine
        .update_config(&json!({"asr":{"provider":"auto"}}))
        .unwrap();
    assert_eq!(status["input_revoked"], "asr_destination_changed");
    assert_eq!(status["interaction_mode"], "off");
    assert_ne!(engine.mic_epoch(), mic);
    assert_ne!(engine.vad_epoch(), vad);
    assert!(!engine.ptt_is_current(&old));
    assert_eq!(
        engine.start_capture("new").unwrap_err(),
        "voice_input_disabled"
    );
    assert_eq!(
        rx.try_iter()
            .filter(|m| matches!(m, PipelineMsg::PttCancel))
            .count(),
        1
    );
    let events = engine.events.lock().unwrap();
    assert_eq!(events.1.back().unwrap().kind, "ptt_expired");
    assert_eq!(events.1.back().unwrap().capture_id.as_deref(), Some("old"));
}

#[test]
fn regrant_preserves_device_not_old_audio_even_for_the_same_mode_and_owner_name() {
    let (engine, _rx) = listening();
    let mut onset = frames::Onset::default();
    let mic = engine.mic_epoch();
    for asr in [
        json!({"provider":"auto"}),
        json!({"cloud_model":"next"}),
        json!({"cloud_api_key":"changed"}),
        json!({"cloud_api_style":"chat_completions_audio"}),
        json!({"cloud_base_url":"https://next.test/v1","cloud_api_key":""}),
    ] {
        let epoch = engine.vad_epoch();
        engine.process_one_mic_frame(
            MicFrame20ms {
                samples_i16: vec![3; MIC_FRAME_SAMPLES_16K],
                peak: 0.0,
                rms: 0.0,
            },
            epoch,
            &mut onset,
            &mut None,
            false,
        );
        engine.start_capture("same").unwrap();
        let old = engine.ptt.lock().unwrap().clone().unwrap();
        let patch = json!({"asr":asr,"vad":{"voice_input_enabled":true,"hands_free_enabled":true}});
        let state = engine.update_config(&patch).unwrap();
        assert_eq!(state["interaction_mode"], "dual_active");
        assert_eq!(engine.mic_epoch(), mic);
        assert_ne!(engine.vad_epoch(), epoch);
        assert_eq!(onset.take_ptt(engine.vad_epoch()).count(), 0);
        engine.start_capture("same").unwrap();
        let next = engine.ptt.lock().unwrap().clone().unwrap();
        let result = engine
            .settle_ptt(
                &old,
                Instant::now(),
                Ok(("old".into(), "fixture".into(), false)),
            )
            .unwrap();
        assert_eq!(result["canceled"], true);
        let fresh = engine.vad_epoch();
        engine.update_config(&patch).unwrap();
        engine
            .update_config(&json!({"asr":{"cloud_api_key":"__KEEP__"}}))
            .unwrap();
        assert!(engine.ptt_is_current(&next));
        assert_eq!(engine.vad_epoch(), fresh);
        engine.cancel_capture("same").unwrap();
    }
    assert_eq!(engine.telemetry.lock().unwrap().total_utterances, 0);
}
