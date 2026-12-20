//! The trusted list is built into mot-voiced, not supplied by the bundle.
use super::DiscoveredSherpaBundle;
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::path::Path;

pub(super) const KEY: &str = "MOT_SHERPA_BUNDLE_DIR";
pub(crate) const VERSION: &str = "sherpa-win-x64-v1";
const FILES: &str = include_str!("../../sherpa-win-x64-v1.sha256");

pub(super) fn describe(root: &Path) -> Result<DiscoveredSherpaBundle, String> {
    if !cfg!(all(windows, target_arch = "x86_64")) {
        return Err("unsupported_sherpa_bundle_platform".into());
    }
    if !root.is_absolute() || root.to_str().is_none() {
        return Err("invalid_sherpa_bundle_directory".into());
    }
    check_path(root, true).map_err(|_| "invalid_sherpa_bundle_directory")?;
    for (_, name) in assets() {
        check_path(&root.join(name), false)
            .map_err(|_| format!("missing_or_invalid_sherpa_asset: {name}"))?;
    }
    let entries = fs::read_dir(root).map_err(|_| "unreadable_sherpa_bundle")?;
    for entry in entries {
        let name = entry.map_err(|_| "unreadable_sherpa_entry")?.file_name();
        if !assets().any(|(_, file)| name == file) {
            return Err("unexpected_sherpa_asset".into());
        }
    }
    Ok(DiscoveredSherpaBundle {
        worker_exe: root.join("talk-local-asr-sherpa.exe"),
        model_dir: root.to_owned(),
        model_id: "zipformer-zh-en-punct-int8-480ms".into(),
        model_family: "transducer".into(),
        tokens: root.join("tokens.txt"),
        encoder: root.join("encoder.int8.onnx"),
        decoder: root.join("decoder.onnx"),
        joiner: Some(root.join("joiner.int8.onnx")),
    })
}

fn assets() -> impl Iterator<Item = (&'static str, &'static str)> {
    FILES
        .lines()
        .map(|line| line.split_once("  ").expect("built-in Sherpa asset"))
}

fn check_path(path: &Path, dir: bool) -> Result<(), ()> {
    let meta = fs::symlink_metadata(path).map_err(|_| ())?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & REPARSE_POINT != 0 {
            return Err(());
        }
    }
    if (dir && meta.is_dir()) || (!dir && meta.is_file()) {
        Ok(())
    } else {
        Err(())
    }
}

// Hold read-only handles until the child exits. Do not rescan 180 MiB on
// status polls, live audio or warm reuse. A replacement child verifies anew.
pub(super) fn verify(root: &Path) -> Result<Vec<File>, String> {
    let mut buffer = vec![0; 128 * 1024];
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1); // FILE_SHARE_READ only
    }
    assets()
        .map(|(expected, name)| {
            let error = || format!("unreadable_sherpa_asset: {name}");
            let mut file = options.open(root.join(name)).map_err(|_| error())?;
            let mut hash = Sha256::new();
            loop {
                let n = file.read(&mut buffer).map_err(|_| error())?;
                if n == 0 {
                    break;
                }
                hash.update(&buffer[..n]);
            }
            if format!("{:x}", hash.finalize()) != expected {
                return Err(format!("sherpa_digest_mismatch: {name}"));
            }
            Ok(file)
        })
        .collect()
}

#[test]
fn pin_covers_exactly_the_frozen_worker_libraries_and_model() {
    use std::collections::BTreeMap;
    let reference: serde_json::Value = serde_json::from_str(include_str!(
        "../../tests/evidence/2026-12-11-first-partial/original-baab/manifest.json"
    ))
    .unwrap();
    let expected: BTreeMap<_, _> = reference["sha256"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(path, digest)| (path.rsplit('\\').next().unwrap(), digest.as_str().unwrap()))
        .filter(|(name, _)| !name.ends_with(".wav") && !name.starts_with("mot_voice_engine-"))
        .collect();
    assert_eq!(assets().count(), 9);
    assert_eq!(expected.len(), 9);
    assert_eq!(
        assets()
            .map(|(digest, name)| (name, digest))
            .collect::<BTreeMap<_, _>>(),
        expected
    );
}
