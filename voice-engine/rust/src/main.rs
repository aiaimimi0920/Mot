use mot_voice_engine::engine::VoiceEngine;
use mot_voice_engine::http::serve_http;
use std::path::PathBuf;

fn main() {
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
            _ => {
                i += 1;
            }
        }
    }

    let engine = VoiceEngine::new(config_path);
    if let Err(err) = serve_http(&listen_addr, engine) {
        eprintln!("[mot-voiced] fatal: {err}");
        std::process::exit(1);
    }
}
