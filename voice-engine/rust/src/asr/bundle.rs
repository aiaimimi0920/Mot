use super::pinned;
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

/// File presence only. Authenticated bytes and a successful inference are
/// separate checks performed by the supervisor at launch and at runtime.
pub fn discover_local_sherpa_bundle(
    override_worker: Option<&str>,
    override_model_dir: Option<&str>,
) -> Option<DiscoveredSherpaBundle> {
    resolve(override_worker, override_model_dir).ok()
}

pub(crate) fn explicit(worker: Option<&str>, model: Option<&str>) -> bool {
    worker.is_some()
        || model.is_some()
        || [pinned::KEY, "MOT_SHERPA_WORKER_EXE", "MOT_SHERPA_MODEL_DIR"]
            .iter()
            .any(|key| std::env::var_os(key).is_some())
}

pub(super) fn resolve(
    worker: Option<&str>,
    model: Option<&str>,
) -> Result<DiscoveredSherpaBundle, String> {
    let worker = worker
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("MOT_SHERPA_WORKER_EXE").map(PathBuf::from));
    let model = model
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("MOT_SHERPA_MODEL_DIR").map(PathBuf::from));
    if let Some(root) = std::env::var_os(pinned::KEY) {
        if worker.is_some() || model.is_some() {
            return Err("conflicting_sherpa_bundle_overrides".into());
        }
        return pinned::describe(Path::new(&root));
    }
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    developer_bundle(worker, model, local.as_deref())
}

fn developer_bundle(
    worker: Option<PathBuf>,
    model: Option<PathBuf>,
    local: Option<&Path>,
) -> Result<DiscoveredSherpaBundle, String> {
    let worker_exe = match worker {
        Some(path) if path.is_file() => {
            fs::canonicalize(path).map_err(|_| "invalid_sherpa_worker_path")?
        }
        Some(_) => return Err("invalid_sherpa_worker_path".into()),
        None => local
            .and_then(find_sherpa_worker_exe)
            .ok_or("local_sherpa_worker_not_found")?,
    };
    if let Some(path) = model {
        let dir = fs::canonicalize(path).map_err(|_| "invalid_sherpa_model_dir")?;
        return inspect_sherpa_model_dir(&worker_exe, &dir)
            .ok_or_else(|| "invalid_sherpa_model_dir".into());
    }
    let model_roots = candidate_sherpa_model_dirs(local.ok_or("local_sherpa_model_not_found")?);
    for dir in model_roots {
        if let Some(bundle) = inspect_sherpa_model_dir(&worker_exe, &dir) {
            return Ok(bundle);
        }
    }
    Err("local_sherpa_model_not_found".into())
}

fn find_sherpa_worker_exe(local: &Path) -> Option<PathBuf> {
    for product in ["Talk", "Mot"] {
        let root = local.join(product).join("runtime");
        if !root.is_dir() {
            continue;
        }
        let direct = root.join("talk-local-asr-sherpa.exe");
        if direct.is_file() && root.join("sherpa-onnx-c-api.dll").is_file() {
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

fn candidate_sherpa_model_dirs(local: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();

    // Preferred model priority: 480ms punctuated bilingual zipformer first!
    let preferred_names = [
        "zipformer-zh-en-punct-int8-480ms",
        "sherpa-onnx-streaming-zipformer-ar_en_id_ja_ru_th_vi_zh-2025-02-10",
        "paraformer-bilingual-zh-en",
    ];
    for product in ["Talk", "Mot"] {
        let base = local.join(product).join("models/sherpa-onnx");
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
        .filter(|p| p.is_file() && p.extension().and_then(|s| s.to_str()) == Some("onnx"))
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

#[test]
fn invalid_overrides_never_select_an_unrelated_installation() {
    let local = tempfile::tempdir().unwrap();
    let root = local.path();
    let runtime = root.join("Talk/runtime");
    let model = root.join("Talk/models/sherpa-onnx/fallback");
    for (dir, files) in [
        (
            &runtime,
            &["talk-local-asr-sherpa.exe", "sherpa-onnx-c-api.dll"][..],
        ),
        (&model, &["tokens.txt", "encoder.onnx", "decoder.onnx"][..]),
    ] {
        fs::create_dir_all(dir).unwrap();
        for file in files {
            fs::write(dir.join(file), b"fixture").unwrap();
        }
    }
    assert_eq!(
        developer_bundle(None, None, Some(root)).unwrap().model_id,
        "fallback"
    );
    for invalid in [root.join("missing"), PathBuf::new(), model.clone()] {
        assert!(developer_bundle(Some(invalid), None, Some(root)).is_err());
    }
    for invalid in [root.join("missing"), PathBuf::new(), runtime] {
        assert!(developer_bundle(None, Some(invalid), Some(root)).is_err());
    }
}
