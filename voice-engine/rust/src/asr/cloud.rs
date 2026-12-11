use super::AsrConfig;
#[cfg(windows)]
use super::CREATE_NO_WINDOW;
use crate::audio_io::encode_mono_16khz_wav;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use serde_json::{json, Value};
use std::fs;
use std::io::Read;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

pub(crate) fn cloud_voice_agent(provider: &str) -> &'static ureq::Agent {
    static AUTO: OnceLock<ureq::Agent> = OnceLock::new();
    static CLOUD: OnceLock<ureq::Agent> = OnceLock::new();
    let (pool, connect_ms, write_secs, read_secs) = if provider.trim().eq_ignore_ascii_case("cloud")
    {
        (&CLOUD, 4_000, 12, 20)
    } else {
        (&AUTO, 650, 10, 18)
    };
    pool.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_millis(connect_ms))
            .timeout_write(Duration::from_secs(write_secs))
            .timeout_read(Duration::from_secs(read_secs))
            .build()
    })
}

#[cfg(test)]
#[test]
fn cloud_voice_agents_are_shared_by_policy() {
    let auto = cloud_voice_agent("auto");
    let cloud = cloud_voice_agent(" CLOUD ");
    assert!(std::ptr::eq(auto, cloud_voice_agent("fallback")));
    assert!(std::ptr::eq(cloud, cloud_voice_agent("cloud")));
    assert!(!std::ptr::eq(auto, cloud));
}

/// Transcribes 16 kHz mono PCM via `/audio/transcriptions` or `/chat/completions`.
pub fn transcribe_cloud_openai(
    cfg: &AsrConfig,
    pcm_16k: &[i16],
) -> Result<(String, String), String> {
    let base = cfg.cloud_base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("cloud_stt_base_url_empty".to_string());
    }
    let wav_bytes = encode_mono_16khz_wav(pcm_16k);
    let model = if cfg.cloud_model.trim().is_empty() {
        "whisper-1"
    } else {
        cfg.cloud_model.trim()
    };

    if cfg.cloud_api_style == "chat_completions_audio" || base.ends_with("/chat/completions") {
        let url = if base.ends_with("/chat/completions") {
            base.to_string()
        } else {
            format!("{base}/chat/completions")
        };
        let b64 = BASE64_STANDARD.encode(&wav_bytes);
        let body = json!({
            "model": model,
            "temperature": 0,
            "messages": [
                {
                    "role": "system",
                    "content": "Transcribe the user's spoken audio verbatim. Output ONLY the transcript text with natural punctuation and no commentary."
                },
                {
                    "role": "user",
                    "content": [
                        {
                            "type": "input_audio",
                            "input_audio": {
                                "data": b64,
                                "format": "wav"
                            }
                        }
                    ]
                }
            ]
        });
        let agent = cloud_voice_agent(&cfg.provider);
        let mut req = agent.post(&url).set("Content-Type", "application/json");
        if !cfg.cloud_api_key.trim().is_empty() {
            req = req.set(
                "Authorization",
                &format!("Bearer {}", cfg.cloud_api_key.trim()),
            );
        }
        let resp = req
            .send_string(&body.to_string())
            .map_err(|e| format!("cloud_chat_audio_stt_failed: {e}"))?;
        let mut raw = String::new();
        resp.into_reader()
            .take(1 << 20)
            .read_to_string(&mut raw)
            .map_err(|e| format!("cloud_stt_read_failed: {e}"))?;
        let parsed: Value =
            serde_json::from_str(&raw).map_err(|e| format!("cloud_stt_json_failed: {e}"))?;
        let txt = parsed["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_string();
        if txt.is_empty() {
            return Err("cloud_chat_audio_stt_empty".to_string());
        }
        return Ok((txt, format!("cloud-chat-audio/{model}")));
    }

    // Standard OpenAI `/audio/transcriptions` multipart/form-data
    let url = if base.ends_with("/audio/transcriptions") {
        base.to_string()
    } else {
        format!("{base}/audio/transcriptions")
    };
    let boundary = format!(
        "----MotVoiceBoundary{:016x}",
        crate::audio_io::now_epoch_ms()
    );
    let mut mp = Vec::with_capacity(wav_bytes.len() + 512);
    let append_field = |buf: &mut Vec<u8>, name: &str, val: &str| {
        buf.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        buf.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n{val}\r\n").as_bytes(),
        );
    };
    append_field(&mut mp, "model", model);
    append_field(&mut mp, "response_format", "json");
    if !cfg.language.trim().is_empty() && cfg.language.trim() != "auto" {
        append_field(&mut mp, "language", cfg.language.trim());
    }
    mp.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    mp.extend_from_slice(
        b"Content-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\n",
    );
    mp.extend_from_slice(b"Content-Type: audio/wav\r\n\r\n");
    mp.extend_from_slice(&wav_bytes);
    mp.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let agent = cloud_voice_agent(&cfg.provider);
    let mut req = agent.post(&url).set(
        "Content-Type",
        &format!("multipart/form-data; boundary={boundary}"),
    );
    if !cfg.cloud_api_key.trim().is_empty() {
        req = req.set(
            "Authorization",
            &format!("Bearer {}", cfg.cloud_api_key.trim()),
        );
    }
    let resp = req
        .send_bytes(&mp)
        .map_err(|e| format!("cloud_audio_transcriptions_failed: {e}"))?;
    let mut raw = String::new();
    resp.into_reader()
        .take(1 << 20)
        .read_to_string(&mut raw)
        .map_err(|e| format!("cloud_stt_read_failed: {e}"))?;
    let parsed: Value =
        serde_json::from_str(&raw).map_err(|e| format!("cloud_stt_json_failed: {e}"))?;
    let txt = parsed["text"].as_str().unwrap_or("").trim().to_string();
    if txt.is_empty() {
        return Err("cloud_audio_transcriptions_empty".to_string());
    }
    Ok((txt, format!("cloud-openai/{model}")))
}

/// Zero-dependency Windows `System.Speech.Recognition` fallback if a machine has neither Cloud STT
/// nor `%LOCALAPPDATA%\Talk` Sherpa-ONNX models installed.
pub fn transcribe_windows_sapi_fallback(pcm_16k: &[i16]) -> Result<(String, String), String> {
    let wav_bytes = encode_mono_16khz_wav(pcm_16k);
    let tmp_path = std::env::temp_dir().join(format!(
        "mot_sapi_asr_{}.wav",
        crate::audio_io::now_epoch_ms()
    ));
    fs::write(&tmp_path, &wav_bytes).map_err(|e| format!("write_sapi_temp_wav_failed: {e}"))?;
    let escaped = tmp_path.to_string_lossy().replace('\'', "''");
    let script = format!(
        "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; \
         Add-Type -AssemblyName System.Speech; \
         $culture = [System.Globalization.CultureInfo]::GetCultureInfo('zh-CN'); \
         $rec = New-Object System.Speech.Recognition.SpeechRecognitionEngine($culture); \
         $rec.LoadGrammar((New-Object System.Speech.Recognition.DictationGrammar)); \
         $rec.SetInputToWaveFile('{escaped}'); \
         $res = $rec.Recognize(); \
         $rec.Dispose(); \
         if ($null -ne $res) {{ Write-Output $res.Text }}"
    );
    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        &script,
    ]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd.output();
    let _ = fs::remove_file(&tmp_path);
    let output = out.map_err(|e| format!("windows_sapi_spawn_failed: {e}"))?;
    let txt = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Ok((txt, "windows-sapi/zh-CN".to_string()))
}
