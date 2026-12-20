#[cfg(windows)]
use super::launch::CREATE_NO_WINDOW;
use super::AsrConfig;
use crate::audio_io::encode_mono_16khz_wav;
use crate::cloud_voice::Endpoint;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use serde_json::{json, Value};
use std::fs;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::process::Command;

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
        let raw = Endpoint::ChatAudio.post(
            &cfg.provider,
            &url,
            &cfg.cloud_api_key,
            "application/json",
            body.to_string().as_bytes(),
        )?;
        let parsed: Value =
            serde_json::from_slice(&raw).map_err(|e| format!("cloud_stt_json_failed: {e}"))?;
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

    let raw = Endpoint::Transcription.post(
        &cfg.provider,
        &url,
        &cfg.cloud_api_key,
        &format!("multipart/form-data; boundary={boundary}"),
        &mp,
    )?;
    let parsed: Value =
        serde_json::from_slice(&raw).map_err(|e| format!("cloud_stt_json_failed: {e}"))?;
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
