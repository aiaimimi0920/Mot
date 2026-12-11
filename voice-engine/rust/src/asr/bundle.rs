use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct DiscoveredSherpaBundle {
    pub worker_exe: PathBuf,
    pub model_dir: PathBuf,
    pub model_id: String,
    pub model_family: String, // "transducer" | "paraformer"
    pub tokens: PathBuf,
    pub encoder: PathBuf,
    pub decoder: PathBuf,
    pub joiner: Option<PathBuf>,
}

/// Automatically discovers `%LOCALAPPDATA%\Talk\runtime\*\talk-local-asr-sherpa.exe` and
/// `%LOCALAPPDATA%\Talk\models\sherpa-onnx\*` (or explicit overrides).
pub fn discover_local_sherpa_bundle(
    override_worker: Option<&str>,
    override_model_dir: Option<&str>,
) -> Option<DiscoveredSherpaBundle> {
    let worker_exe = find_sherpa_worker_exe(override_worker)?;
    let model_roots = candidate_sherpa_model_dirs(override_model_dir);
    for dir in model_roots {
        if let Some(bundle) = inspect_sherpa_model_dir(&worker_exe, &dir) {
            return Some(bundle);
        }
    }
    None
}

fn find_sherpa_worker_exe(override_worker: Option<&str>) -> Option<PathBuf> {
    if let Some(raw) = override_worker.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(raw);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(env_p) = std::env::var("MOT_SHERPA_WORKER_EXE") {
        let p = PathBuf::from(env_p.trim());
        if p.is_file() {
            return Some(p);
        }
    }

    let mut roots = Vec::new();
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        roots.push(PathBuf::from(&local_app).join("Talk").join("runtime"));
        roots.push(PathBuf::from(&local_app).join("Mot").join("runtime"));
    }
    roots.push(PathBuf::from(r"C:\Users\vmjcv\AppData\Local\Talk\runtime"));

    for root in roots {
        if !root.is_dir() {
            continue;
        }
        let direct = root.join("talk-local-asr-sherpa.exe");
        if direct.is_file() {
            return Some(direct);
        }
        if let Ok(entries) = fs::read_dir(&root) {
            for entry in entries.flatten() {
                let candidate = entry.path().join("talk-local-asr-sherpa.exe");
                let dll = entry.path().join("sherpa-onnx-c-api.dll");
                if candidate.is_file() && dll.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn candidate_sherpa_model_dirs(override_model_dir: Option<&str>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(raw) = override_model_dir.map(str::trim).filter(|s| !s.is_empty()) {
        out.push(PathBuf::from(raw));
    }
    if let Ok(env_d) = std::env::var("MOT_SHERPA_MODEL_DIR") {
        if !env_d.trim().is_empty() {
            out.push(PathBuf::from(env_d.trim()));
        }
    }

    let mut bases = Vec::new();
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        bases.push(
            PathBuf::from(&local_app)
                .join("Talk")
                .join("models")
                .join("sherpa-onnx"),
        );
        bases.push(
            PathBuf::from(&local_app)
                .join("Mot")
                .join("models")
                .join("sherpa-onnx"),
        );
    }
    bases.push(PathBuf::from(
        r"C:\Users\vmjcv\AppData\Local\Talk\models\sherpa-onnx",
    ));

    // Preferred model priority: 480ms punctuated bilingual zipformer first!
    let preferred_names = [
        "zipformer-zh-en-punct-int8-480ms",
        "sherpa-onnx-streaming-zipformer-ar_en_id_ja_ru_th_vi_zh-2025-02-10",
        "paraformer-bilingual-zh-en",
    ];
    for base in &bases {
        for name in &preferred_names {
            let p = base.join(name);
            if p.is_dir() && !out.contains(&p) {
                out.push(p);
            }
        }
        if let Ok(entries) = fs::read_dir(base) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() && !out.contains(&p) {
                    out.push(p);
                }
            }
        }
    }
    out
}

fn inspect_sherpa_model_dir(worker_exe: &Path, dir: &Path) -> Option<DiscoveredSherpaBundle> {
    let tokens = dir.join("tokens.txt");
    if !tokens.is_file() {
        return None;
    }
    let files: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("onnx"))
        .collect();

    let pick_onnx = |needle: &str, prefer_int8: bool| -> Option<PathBuf> {
        let mut matches: Vec<PathBuf> = files
            .iter()
            .filter(|p| {
                p.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|n| n.to_ascii_lowercase().contains(needle))
            })
            .cloned()
            .collect();
        matches.sort_by_key(|p| {
            let is_int8 = p
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.contains("int8"));
            if prefer_int8 {
                !is_int8
            } else {
                is_int8
            }
        });
        matches.into_iter().next()
    };

    let encoder = pick_onnx("encoder", true)?;
    let decoder = pick_onnx("decoder", false).or_else(|| pick_onnx("decoder", true))?;
    let joiner = pick_onnx("joiner", true);
    let model_family = if joiner.is_some() {
        "transducer".to_string()
    } else {
        "paraformer".to_string()
    };
    let model_id = dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("sherpa-online-model")
        .to_string();

    Some(DiscoveredSherpaBundle {
        worker_exe: worker_exe.to_path_buf(),
        model_dir: dir.to_path_buf(),
        model_id,
        model_family,
        tokens,
        encoder,
        decoder,
        joiner,
    })
}
