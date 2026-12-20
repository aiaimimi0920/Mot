"""Windows: exercise a pinned, private Sherpa bundle, worker restart and daemon crash."""

import argparse
import base64
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from paired_ptt_builds import REFERENCE, fingerprints
from probe_first_partial import digest, read_stages
from probe_sherpa_startup import wait_for_status
from probe_voice_access import require
from probe_voice_latency import call
from sherpa_children import private_daemon, wait_for_exit, worker


HERE = Path(__file__).resolve().parent
WORKER = "talk-local-asr-sherpa.exe"
VERSION = "sherpa-win-x64-v1"
MODEL = "zipformer-zh-en-punct-int8-480ms"


def reject(exe, env, reason):
    with tempfile.TemporaryFile() as log, private_daemon(exe, env=env, stderr=log) as (_, proc):
        require(proc.wait(timeout=10) == 1, "invalid bundle was not rejected at startup")
        log.seek(0)
        stderr = log.read()
        require(reason.encode() in stderr and b"listening on" not in stderr,
                f"expected startup rejection: {reason}")


def negative_checks(exe, root, env, assets):
    # A real Talk installation may exist in LOCALAPPDATA, but cannot repair these.
    for key, reason in (("MOT_SHERPA_WORKER_EXE", "invalid_sherpa_worker_path"),
                        ("MOT_SHERPA_MODEL_DIR", "invalid_sherpa_model_dir")):
        legacy = dict(env)
        legacy.pop("MOT_SHERPA_BUNDLE_DIR")
        legacy[key] = str(root / "absent")
        legacy.setdefault("MOT_SHERPA_WORKER_EXE", str(root / WORKER))
        reject(exe, legacy, reason)
    reject(exe, dict(env, MOT_SHERPA_MODEL_DIR=str(root)), "conflicting_sherpa_bundle_overrides")
    for name in assets:
        path = root / name
        moved = path.rename(root.parent / name)
        try:
            reject(exe, env, f"missing_or_invalid_sherpa_asset: {name}")
        finally:
            moved.rename(path)
        with path.open("r+b") as f:
            first = f.read(1)
            f.seek(0)
            f.write(bytes([first[0] ^ 1]))
        try:
            reject(exe, env, f"sherpa_digest_mismatch: {name}")
        finally:
            with path.open("r+b") as f:
                f.write(first)
    extra = root / "unexpected.dll"
    extra.write_bytes(b"fixture")
    reject(exe, env, "unexpected_sherpa_asset")
    extra.rename(root.parent / extra.name)
    print(f"PASS {len(assets)} missing + {len(assets)} corrupted, extra DLL, conflicting and invalid overrides")


def ready(client, proc):
    status = wait_for_status(client, proc, lambda s: s["sherpa_ready"], 25)
    require(status["sherpa_verified_bundle"] == VERSION and status["sherpa_model_id"] == MODEL
            and status["active_asr_route"] == "local-sherpa/" + MODEL
            and not status["mic_hw_active"], "unexpected runtime or hardware capture")


def recognize(client, name, reference):
    wav = (HERE / "fixtures/ptt-first-partial" / name).read_bytes()
    reply = call(client, "inject_wav", {"mode": "ptt", "wav_base64": base64.b64encode(wav).decode()})
    require(reply["asr_engine"] == reference["engine"] == "sherpa-onnx/" + MODEL
            and reply["text"] == reference["text"] and reply["text"].strip()
            and reply["event_seq"], f"{name}: wrong engine or final transcript")


def exercise(exe, env, root, expected):
    name = next(iter(expected))
    with private_daemon(exe, env=env) as (client, proc):
        ready(client, proc)
        initial = worker(proc, root)
        for sample, reference in expected.items():
            recognize(client, sample, reference)
        require(call(client, "status")["total_utterances"] == len(expected), "lost or duplicate final")
        require(worker(proc, root, stop=True) == initial, "worker not reused")
        status = call(client, "status")
        require(not status["sherpa_ready"] and not status["sherpa_verified_bundle"]
                and status["active_asr_route"] == "local-sherpa/not-ready", "stale readiness")
        # A fresh worker must revalidate the directory instead of trusting
        # the previous worker's files or silently using Windows recognition.
        extra = (root.parent / "unexpected.dll").rename(root / "unexpected.dll")
        try:
            recognize(client, name, expected[name])
        except RuntimeError as error:
            require("unexpected_sherpa_asset" in str(error), "wrong error on failed revalidation")
        else:
            raise RuntimeError("unverified replacement accepted")
        finally:
            extra.rename(root.parent / extra.name)
        require(call(client, "status")["total_utterances"] == len(expected), "unverified final after crash")
        recognize(client, name, expected[name])
        ready(client, proc)
        replacement = worker(proc, root)
        require(replacement != initial, "worker not replaced exactly once")
        print(f"PASS {len(expected)} frozen WAVs: exact Sherpa finals, one worker; crash and recovery")
        with private_daemon(exe, env=env) as (peer, other):
            ready(peer, other)
            peer_worker = worker(other, root)
            require(peer_worker != replacement, "worker shared across jobs")
            proc.kill()  # only this parent, not taskkill /T
            proc.wait(timeout=5)
            wait_for_exit(proc)
            require(worker(other, root) == peer_worker, "peer worker was replaced")
            recognize(peer, name, expected[name])
        print("PASS both process trees exited; parent-only termination preserved the peer's worker")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--runtime", type=Path, required=True)
    parser.add_argument("--model", type=Path, required=True)
    args = parser.parse_args()
    exe = args.exe.resolve(strict=True)
    _, pinned = fingerprints(json.loads(REFERENCE.read_text(encoding="utf-8")))
    assets = {k: v for k, v in pinned.items() if not k.endswith(".wav")}
    expected = read_stages(REFERENCE.with_name("01-threads2.log"), wire_only=True)
    require(len(assets) == 9 and len(expected) == 18 and expected.keys() == pinned.keys() - assets.keys(),
            "incomplete frozen reference")
    for name in expected:
        require(digest(HERE / "fixtures/ptt-first-partial" / name) == pinned[name], f"{name} changed")
    with tempfile.TemporaryDirectory(prefix="mot-pinned-") as tmp:
        root = Path(tmp).resolve() / "sherpa"
        subprocess.run([sys.executable, "-B", HERE.parent / "stage_sherpa_bundle.py",
                        "--runtime", args.runtime, "--model", args.model, "--out", root], check=True)
        require({p.name: digest(p) for p in root.iterdir()} == assets, "wrong staged assets")
        env = dict(os.environ, MOT_SHERPA_BUNDLE_DIR=str(root), MOT_VOICE_DISABLE_HW_AUDIO="1")
        for key in ("MOT_SHERPA_WORKER_EXE", "MOT_SHERPA_MODEL_DIR"):
            env.pop(key, None)
        negative_checks(exe, root, env, assets)
        # Exercise only this private installation. This is not a clean Windows VM.
        env["LOCALAPPDATA"] = tmp
        exercise(exe, env, root, expected)
    print("PASS daemon sha256:", digest(exe))


if __name__ == "__main__":
    main()
