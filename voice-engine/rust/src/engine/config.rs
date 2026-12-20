//! Device preferences persist; microphone consent belongs to the running session.
use super::VoiceServiceConfig;
use serde_json::Value;
use std::io::{self, Write};
use std::path::Path;

fn disable_input(cfg: &mut VoiceServiceConfig) {
    cfg.vad.voice_input_enabled = false;
    cfg.vad.hands_free_enabled = false;
}

pub(super) fn load(path: Option<&Path>) -> Result<VoiceServiceConfig, String> {
    let Some(path) = path else {
        return Ok(VoiceServiceConfig::default());
    };
    let raw = match std::fs::read(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(VoiceServiceConfig::default()),
        Err(e) => return Err(format!("voice_config_read_failed: {e}")),
    };
    // A serde error may include a string from the file, including a secret.
    let mut cfg: VoiceServiceConfig = serde_json::from_slice(&raw)
        .map_err(|e| format!("invalid_voice_config at {}:{}", e.line(), e.column()))?;
    disable_input(&mut cfg);
    for base in [&cfg.asr.cloud_base_url, &cfg.tts.cloud_base_url] {
        validate_base(base)?;
    }
    for provider in [&cfg.asr.provider, &cfg.tts.provider] {
        validate_provider(provider)?;
    }
    validate_style(&cfg.asr.cloud_api_style)?;
    for field in [
        &cfg.asr.cloud_api_key,
        &cfg.tts.cloud_api_key,
        &cfg.asr.cloud_model,
        &cfg.tts.cloud_model,
        &cfg.asr.language,
        &cfg.tts.cloud_voice,
    ] {
        validate_field(field)?;
    }
    Ok(cfg)
}

pub(super) fn save(path: Option<&Path>, cfg: &VoiceServiceConfig) -> Result<(), String> {
    let Some(path) = path else { return Ok(()) };
    let mut preferences = cfg.clone();
    disable_input(&mut preferences);
    let bytes = serde_json::to_vec_pretty(&preferences).map_err(|_| "invalid_voice_preferences")?;
    let write = || -> io::Result<()> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        std::fs::create_dir_all(parent)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        tmp.write_all(&bytes)?;
        tmp.as_file().sync_all()?;
        tmp.persist(path).map_err(|e| e.error)?;
        Ok(())
    };
    write().map_err(|e| format!("voice_config_save_failed: {e}"))
}

fn validate_base(raw: &str) -> Result<(), String> {
    if raw.is_empty() {
        return Ok(());
    }
    let invalid = "invalid_voice_cloud_url";
    let url = url::Url::parse(raw).map_err(|_| invalid)?;
    let local = matches!(url.host(), Some(url::Host::Ipv4(ip)) if ip.is_loopback())
        || matches!(url.host(), Some(url::Host::Ipv6(ip)) if ip.is_loopback());
    if !(url.scheme() == "https" || (url.scheme() == "http" && local))
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || raw.contains(['\\', '\r', '\n', '\t'])
    {
        return Err(invalid.into());
    }
    Ok(())
}

fn validate_provider(provider: &str) -> Result<(), &'static str> {
    if ["local", "auto", "cloud"]
        .iter()
        .any(|v| provider.trim().eq_ignore_ascii_case(v))
    {
        Ok(())
    } else {
        Err("invalid_voice_provider")
    }
}

fn validate_style(style: &str) -> Result<(), &'static str> {
    match style {
        "audio_transcriptions" | "chat_completions_audio" => Ok(()),
        _ => Err("invalid_voice_cloud_api_style"),
    }
}

fn validate_field(raw: &str) -> Result<(), &'static str> {
    if raw.chars().any(char::is_control) {
        Err("invalid_voice_provider_config")
    } else {
        Ok(())
    }
}

pub(super) fn validate_patch(req: &Value, current: &VoiceServiceConfig) -> Result<(), String> {
    for (name, base, key) in [
        (
            "asr",
            &current.asr.cloud_base_url,
            &current.asr.cloud_api_key,
        ),
        (
            "tts",
            &current.tts.cloud_base_url,
            &current.tts.cloud_api_key,
        ),
    ] {
        let Some(patch) = req.get(name) else { continue };
        if !patch.is_object() {
            return Err("invalid_voice_provider_config".into());
        }
        if let Some(p) = patch.get("provider") {
            validate_provider(p.as_str().ok_or("invalid_voice_provider")?)?;
        }
        if name == "asr" {
            if let Some(style) = patch.get("cloud_api_style") {
                validate_style(style.as_str().ok_or("invalid_voice_cloud_api_style")?)?;
            }
        }
        for field in ["cloud_api_key", "cloud_model", "language", "cloud_voice"] {
            if let Some(raw) = patch.get(field) {
                validate_field(raw.as_str().ok_or("invalid_voice_provider_config")?)?;
            }
        }
        if let Some(value) = patch.get("cloud_base_url") {
            let next = value.as_str().ok_or("invalid_voice_cloud_url")?.trim();
            validate_base(next)?;
            if !key.is_empty()
                && next.trim_end_matches('/') != base.trim_end_matches('/')
                && patch.get("cloud_api_key").is_none_or(|v| v == "__KEEP__")
            {
                return Err("changing_voice_url_requires_explicit_key_or_clear".into());
            }
        }
    }
    if let Some(vad) = req.get("vad") {
        if !vad.is_object()
            || [
                "voice_input_enabled",
                "hands_free_enabled",
                "barge_in_enabled",
            ]
            .iter()
            .any(|key| vad.get(*key).is_some_and(|v| !v.is_boolean()))
        {
            return Err("invalid_voice_input_settings".into());
        }
        if vad["hands_free_enabled"] == true && vad["voice_input_enabled"] == false {
            return Err("conflicting_voice_mode".into());
        }
    }
    Ok(())
}

pub(super) fn change_mode(req: &Value, cfg: &mut VoiceServiceConfig) -> Result<bool, String> {
    let fields = req.as_object().ok_or("invalid_voice_mode")?;
    if fields.is_empty()
        || fields.iter().any(|(k, v)| match k.as_str() {
            "mode" => !v.is_string(),
            "hands_free_enabled" | "tts_enabled" | "barge_in_enabled" => !v.is_boolean(),
            _ => true,
        })
    {
        return Err("invalid_voice_mode".into());
    }
    let hands_free = req["hands_free_enabled"].as_bool();
    if let Some(mode) = req["mode"].as_str() {
        let (input, dual) = match mode.trim() {
            "dual" | "dual_active" | "hands_free_vad" | "both" => (true, true),
            "ptt" | "push_to_talk" | "ptt_only" | "push_to_talk_only" => (true, false),
            "off" | "disabled" => (false, false),
            _ => return Err("unsupported_voice_mode".into()),
        };
        if hands_free.is_some_and(|hf| hf != dual) {
            return Err("conflicting_voice_mode".into());
        }
        cfg.vad.voice_input_enabled = input;
        cfg.vad.hands_free_enabled = dual;
    } else if let Some(hf) = hands_free {
        cfg.vad.hands_free_enabled = hf;
        cfg.vad.voice_input_enabled |= hf;
    }
    if let Some(enabled) = req["tts_enabled"].as_bool() {
        cfg.tts.enabled = enabled;
    }
    if let Some(enabled) = req["barge_in_enabled"].as_bool() {
        cfg.vad.barge_in_enabled = enabled;
    }
    Ok(fields.contains_key("tts_enabled") || fields.contains_key("barge_in_enabled"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::VoiceEngine;
    use serde_json::json;
    use std::sync::mpsc;

    #[test]
    fn missing_corrupt_and_legacy_settings_never_start_the_mic() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("voice.json");
        assert!(!load(None).unwrap().vad.voice_input_enabled);
        assert!(!load(Some(&path)).unwrap().vad.voice_input_enabled);
        std::fs::write(&path, b"{").unwrap();
        assert!(load(Some(&path)).is_err());
        assert!(load(Some(tmp.path())).is_err());
        let mut cfg = VoiceServiceConfig::default();
        cfg.vad.voice_input_enabled = true;
        cfg.vad.hands_free_enabled = true;
        cfg.tts.enabled = false;
        std::fs::write(&path, serde_json::to_vec(&cfg).unwrap()).unwrap();
        let loaded = load(Some(&path)).unwrap();
        assert!(
            !loaded.vad.voice_input_enabled
                && !loaded.vad.hands_free_enabled
                && !loaded.tts.enabled
        );
        save(Some(&path), &cfg).unwrap();
        let disk: VoiceServiceConfig =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert!(!disk.vad.voice_input_enabled && !disk.vad.hands_free_enabled);
    }

    #[test]
    fn rejects_ambiguous_enabling_and_moving_stored_keys() {
        let mut cfg = VoiceServiceConfig::default();
        for patch in [
            json!({"mode":null}),
            json!({"mode":"off","hands_free_enabled":true}),
            json!({"mode":"dual","tts_enabled":"false"}),
            json!({"mode":"ptt","extra":false}),
        ] {
            assert!(change_mode(&patch, &mut cfg).is_err());
            assert!(!cfg.vad.voice_input_enabled);
        }
        for url in [
            "https://user:pass@host",
            "http://example.test",
            "https://host?key=1",
            "file:///test",
        ] {
            assert!(validate_base(url).is_err());
        }
        cfg.asr.cloud_api_key = "private".into();
        cfg.asr.cloud_base_url = "https://one.test/v1".into();
        for patch in [
            json!({"asr":{"cloud_base_url":"https://two.test","cloud_api_key":"__KEEP__"}}),
            json!({"asr":{"cloud_base_url":"https://two.test"}}),
            json!({"vad":{"voice_input_enabled":"true"}}),
        ] {
            assert!(validate_patch(&patch, &cfg).is_err());
        }
        validate_patch(
            &json!({"asr":{"cloud_base_url":"http://127.0.0.1:8192","cloud_api_key":""}}),
            &cfg,
        )
        .unwrap();
    }

    #[test]
    fn failed_save_never_enables_capture_and_does_not_prevent_mute() {
        let tmp = tempfile::tempdir().unwrap();
        let (tx, _rx) = mpsc::channel();
        let engine = VoiceEngine::unstarted(
            Some(tmp.path().to_owned()),
            VoiceServiceConfig::default(),
            tx,
        );
        assert_eq!(engine.ptt_start().unwrap_err(), "voice_input_disabled");
        assert!(engine
            .update_config(&json!({"vad":{"voice_input_enabled":true}}))
            .is_err());
        assert!(!engine.current_config().vad.voice_input_enabled);
        let status = engine.update_mode(&json!({"mode":"ptt"})).unwrap();
        assert_eq!(status["push_to_talk_enabled"], true);
        engine.ptt_start().unwrap();
        assert!(engine
            .update_mode(&json!({"mode":"off","tts_enabled":false}))
            .is_err());
        assert!(!engine.current_config().vad.voice_input_enabled);
        assert!(!engine.current_config().tts.enabled);
    }
}
