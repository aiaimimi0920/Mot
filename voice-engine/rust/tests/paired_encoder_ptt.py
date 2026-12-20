"""Paced Windows PTT gate for explicit vs automatic online transducer detection.

Use the SAME latency-probe worker, test binary and frozen assets on all four
legs. This is separate from the installed-worker, two-build wire-only gate.
"""

import argparse
import json
import os
from pathlib import Path
import re

import probe_first_partial as probe
from paired_encoder_boot import inputs, local
from paired_ptt_builds import ORDER, REFERENCE, check_load, fingerprints, require_quiet
from probe_sherpa_bundle import MODEL, WORKER

WAVS = Path(__file__).resolve().parent / "fixtures/ptt-first-partial"
SETTINGS = {"feed_ms": 20, "upload_ms": 80, "tail_ms": 360, "worker_tail_ms": 0, "threads": 2}


def frozen():
    _, pinned = fingerprints(json.loads(REFERENCE.read_text(encoding="utf-8")))
    del pinned[WORKER]
    return pinned


def identify(exe, runtime, model):
    assets = inputs(runtime, model)
    worker = assets.pop(WORKER)
    wavs = {p.name: probe.digest(local(p)) for p in WAVS.glob("*.wav")}
    if len(wavs) != 18 or {**assets, **wavs} != frozen():
        raise ValueError("expected the frozen WAVs and runtime")
    return {"test": probe.digest(exe), "worker": worker, "assets": {**assets, **wavs},
            "settings": SETTINGS}


def launch_env(runtime, model, leg):
    env = dict(os.environ, MOT_VOICE_DISABLE_HW_AUDIO="1", MOT_PTT_PROBE_WAV_DIR=str(WAVS),
               MOT_PTT_PROBE_TAIL_MS="360", MOT_PTT_PROBE_WORKER_TAIL_MS="0",
               MOT_PTT_PROBE_FIRST_STAGES="1", MOT_PTT_PROBE_SHERPA_THREADS="2",
               MOT_SHERPA_WORKER_EXE=str(runtime / WORKER), MOT_SHERPA_MODEL_DIR=str(model),
               PATH=str(runtime) + os.pathsep + os.environ["PATH"])
    env.pop("MOT_SHERPA_BUNDLE_DIR", None)
    env.pop("MOT_PTT_PROBE_MODEL_TYPE", None)
    if leg.startswith("B"):
        env["MOT_PTT_PROBE_MODEL_TYPE"] = "zipformer2"
    return env


def cold_record(log, expected, leg):
    text = log.read_text(encoding="utf-8")
    records = re.findall(r"^cold_press=(.*)$", text, re.M)
    wire = re.findall(r"^ptt_wire_final=(.*)$", text, re.M)
    threads = re.findall(r"^ptt_config sherpa_threads=(.*)$", text, re.M)
    if re.findall(r"^ptt_model_type=(.*)$", text, re.M) != ["zipformer2" if leg.startswith("B") else "auto"]:
        raise ValueError("unexpected cold worker dispatch")
    if (len(records) != 1 or len(wire) != 1 or threads != ["2"]
            or "test result: ok. 1 passed;" not in text):
        raise ValueError("incomplete cold PTT run or worker replacement")
    row = json.loads(records[0])
    if (row["text"] != json.loads(wire[0]) or row["text"] != expected["text"]
            or not row["text"].strip() or row["engine"] != expected["engine"]):
        raise ValueError("wrong engine, fallback or changed cold final")
    return row


def cold_press(out, exe, runtime, model):
    """Loaded cold-start diagnostic, not eligible for the warm subtitle gate."""
    from sherpa_children import probe_load

    identity = identify(exe, runtime, model)
    expected = probe.read_stages(REFERENCE.with_name("01-threads2.log"), wire_only=True)["frames-80.wav"]
    out.mkdir(parents=True, exist_ok=False)
    test = "engine::ptt_probe::cold_press_during_worker_start"
    rows = []
    with (out / "cold.jsonl").open("x", encoding="utf-8") as results:
        print(json.dumps(identity), file=results, flush=True)
        for i, leg in enumerate(ORDER * 3):
            path = out / f"{i:02d}-{leg}.log"
            row = {"leg": leg, "before": probe_load()}
            try:
                with path.open("x", encoding="utf-8", newline="\n") as log:
                    probe.run_probe([str(exe), test, "--ignored", "--exact", "--nocapture"],
                                    launch_env(runtime, model, leg), log)
                row.update(cold_record(path, expected, leg))
            finally:
                row["after"] = probe_load()
                print(json.dumps(row, ensure_ascii=False), file=results, flush=True)
                print(row, flush=True)
            rows.append(row)
        if identity != identify(exe, runtime, model):
            raise ValueError("input changed during cold comparison")
    for label in "AB":
        group = [r for r in rows if r["leg"][0] == label]
        for key in ("started_ms", "warmup_ms", "release_ms"):
            print(label, key, probe.summarize([r[key] for r in group]))


def measure(out, exe, runtime, model):
    from sherpa_children import probe_load

    identity = identify(exe, runtime, model)
    expected = reference(identity)
    last = 0
    out.mkdir(parents=True, exist_ok=False)
    with (out / "load.jsonl").open("x", encoding="utf-8") as load:
        def observe(leg, stage):
            row = {"leg": leg, "stage": stage, **probe_load()}
            print(json.dumps(row), file=load, flush=True)
            return row

        for leg in ORDER:
            require_quiet(observe(leg, "before"))
            env = launch_env(runtime, model, leg)
            print(leg, flush=True)
            try:
                with (out / f"{leg}.log").open("x", encoding="utf-8", newline="\n") as log:
                    probe.run_probe([str(exe), probe.TEST, "--ignored", "--exact", "--nocapture"], env, log)
            finally:
                after = observe(leg, "after")
            require_quiet(after)
            if identity != identify(exe, runtime, model):
                raise ValueError(f"{leg}: input changed during comparison")
            # A successful Rust exit only proves delivery of the final. Stop
            # immediately on missing partials, even on a quiet control leg.
            _, _, last = read_leg(out, leg, expected, last)
    (out / "manifest.json").write_text(json.dumps(identity, indent=2), encoding="utf-8")


def verify_leg(leg, rows, expected, last):
    if rows.keys() != expected.keys():
        raise ValueError(f"{leg}: incomplete WAV coverage")
    hint = "zipformer2" if leg.startswith("B") else None
    for name, row in rows.items():
        t = row["anchors"]
        if t["feed_ticks"] <= last:
            raise ValueError(f"{leg}: replayed or out-of-order sample")
        last = t["event_ticks"]
        if "model_type" not in t["worker"] or t["worker"]["model_type"] != hint:
            raise ValueError(f"{leg}: missing or wrong worker model type")
        if (row["text"] != expected[name]["text"] or row["engine"] != "sherpa-onnx/" + MODEL
                or row["engine"] != expected[name]["engine"]):
            raise ValueError(f"{leg}/{name}: changed frozen final or engine")
    return last


def reference(manifest):
    if (manifest["settings"] != SETTINGS or manifest["assets"] != frozen()
            or not all(re.fullmatch("[a-f0-9]{64}", manifest[k]) for k in ("test", "worker"))):
        raise ValueError("wrong settings or fingerprints")
    expected = probe.read_stages(REFERENCE.with_name("01-threads2.log"), wire_only=True)
    if len(expected) != 18 or expected.keys() != {k for k in manifest["assets"] if k.endswith(".wav")}:
        raise ValueError("incomplete frozen reference")
    return expected


def read_leg(out, leg, expected, last):
    log = out / f"{leg}.log"
    text = log.read_text(encoding="utf-8")
    times = re.findall(r"^ptt_warmup_ms=(\d+\.\d+)$", text, re.M)
    threads = re.findall(r"^ptt_config sherpa_threads=(.*)$", text, re.M)
    if len(times) != 1 or float(times[0]) <= 0 or threads != ["2"]:
        raise ValueError(f"{leg}: missing or repeated worker launch")
    rows = probe.read_stages(log)
    return rows, float(times[0]), verify_leg(leg, rows, expected, last)


def analyze(out):
    check_load(out / "load.jsonl")
    expected = reference(json.loads((out / "manifest.json").read_text(encoding="utf-8")))
    groups = {"A": [], "B": []}
    last = 0
    warmup = {}
    for leg in ORDER:
        rows, warmup[leg], last = read_leg(out, leg, expected, last)
        groups[leg[0]].append(rows)
    stats = probe.report(groups)
    checks = probe.compare(groups, stats, "A", "B")
    return {"warmup_ms": warmup, "statistics": stats, "checks": checks, "passed": all(checks.values())}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("test-exe", "runtime", "model"):
        parser.add_argument("--" + name, type=Path)
    parser.add_argument("--out", type=Path, required=True)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--analyze", action="store_true")
    mode.add_argument("--cold-press", action="store_true", help="separate cold PTT diagnostic; no hot gate")
    args = parser.parse_args()
    out = local(args.out)
    if not args.analyze:
        if not all([args.test_exe, args.runtime, args.model]):
            parser.error("measurement requires --test-exe --runtime --model")
        paths = (out, local(args.test_exe), local(args.runtime), local(args.model))
        if args.cold_press:
            cold_press(*paths)
            return 0
        measure(*paths)
    result = analyze(out)
    if not args.analyze:
        (out / "comparison.json").write_text(json.dumps(result, indent=2), encoding="utf-8")
    return int(not result["passed"])


if __name__ == "__main__":
    raise SystemExit(main())
