use mot_voice_engine::engine::VoiceEngine;
use mot_voice_engine::http::VoiceListener;
use std::path::PathBuf;
#[cfg(windows)]
mod worker_job;

fn main() {
    if let Err(err) = run() {
        eprintln!("[mot-voiced] fatal: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut listen_addr = String::from("127.0.0.1:19450");
    let mut config_path = Some(PathBuf::from("build/live-demo/voice-config.json"));

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--listen" if i + 1 < args.len() => {
                listen_addr = args[i + 1].clone();
                i += 2;
            }
            "--config" if i + 1 < args.len() => {
                let raw = args[i + 1].trim();
                config_path = if raw.is_empty() {
                    None
                } else {
                    Some(PathBuf::from(raw))
                };
                i += 2;
            }
            "--no-config-file" => {
                config_path = None;
                i += 1;
            }
            _ => return Err("invalid or incomplete mot-voiced option".into()),
        }
    }

    let listener = VoiceListener::bind(&listen_addr)?;
    // Single-threaded startup: do not delegate control-plane credentials to ASR/TTS workers.
    std::env::remove_var("MOT_VOICE_TOKEN");
    std::env::remove_var("MOT_VOICE_ADMIN_TOKEN");
    #[cfg(windows)]
    worker_job::bind_process_tree().map_err(|e| format!("voice_worker_job_failed: {e}"))?;
    listener.serve(VoiceEngine::try_new(config_path)?)
}
