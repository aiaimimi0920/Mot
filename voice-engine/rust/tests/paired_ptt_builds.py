"""ABBA build comparison with the frozen installed Sherpa, model and 18 WAVs."""

import argparse
import json
import os
from pathlib import Path, PureWindowsPath
import re
import subprocess
import sys

import probe_first_partial as probe


HERE = Path(__file__).resolve().parent
REFERENCE = HERE / "evidence/2026-12-11-first-partial/original-baab/manifest.json"
ORDER = ("A1", "B1", "B2", "A2")


def require_quiet(row):
    if any(type(row.get(k)) is not int or row[k] < 0 for k in ("available_mib", "compilers")):
        raise ValueError("invalid load observation")
    if row["compilers"] or row["available_mib"] < 6144:
        raise ValueError(f"concurrent compiler or insufficient available memory: {row}")


def measure(args, out):
    from sherpa_children import probe_load

    with (out / "load.jsonl").open("x", encoding="utf-8") as log:
        def observe(leg, stage):
            row = {"leg": leg, "stage": stage, **probe_load()}
            print(json.dumps(row), file=log, flush=True)
            return row

        for leg in ORDER:
            require_quiet(observe(leg, "before"))
            exe = args.baseline if leg.startswith("A") else args.candidate
            print(f"{leg}: {exe.name}", flush=True)
            try:
                subprocess.run([sys.executable, "-B", HERE / "probe_first_partial.py",
                                "--test-exe", exe, "--worker", args.runtime / "talk-local-asr-sherpa.exe",
                                "--runtime", args.runtime, "--model", args.model,
                                "--out", out / leg, "--wire-only", "--order", "2"],
                               env=dict(os.environ, MOT_VOICE_DISABLE_HW_AUDIO="1"), check=True)
            finally:
                after = observe(leg, "after")
            require_quiet(after)


def check_load(log):
    expected = [(leg, stage) for leg in ORDER for stage in ("before", "after")]
    rows = [json.loads(line) for line in log.read_text(encoding="utf-8").splitlines()]
    if [(row["leg"], row["stage"]) for row in rows] != expected:
        raise ValueError("incomplete or out-of-order load observations")
    for row in rows:
        require_quiet(row)


def fingerprints(manifest):
    files = {}
    build = None
    for path, digest in manifest["sha256"].items():
        name = PureWindowsPath(path).name
        if not re.fullmatch("[0-9a-f]{64}", digest):
            raise ValueError(f"invalid digest: {name}")
        if re.fullmatch(r"mot_voice_engine-[0-9a-f]+\.exe", name):
            if build:
                raise ValueError("ambiguous test binary")
            build = digest
        else:
            if name in files:
                raise ValueError(f"duplicate input: {name}")
            files[name] = digest
    if build is None:
        raise ValueError("missing test binary")
    return build, files


def analyze(out):
    load_log = out / "load.jsonl"
    if load_log.exists():
        check_load(load_log)
    else:
        print("Legacy run: no compiler/memory observations available")
    _, pinned = fingerprints(json.loads(REFERENCE.read_text(encoding="utf-8")))
    names = {name for name in pinned if name.endswith(".wav")}
    builds = {}
    groups = {"A": [], "B": []}
    previous_end = 0
    for leg in ORDER:
        path = out / leg
        manifest = json.loads((path / "manifest.json").read_text(encoding="utf-8"))
        build, inputs = fingerprints(manifest)
        if inputs != pinned or len(names) != 18 or manifest["sample_count"] != len(names):
            raise ValueError(f"{leg}: frozen worker/DLL/model/WAV inputs changed")
        if (manifest["order"] != [2] or manifest["wire_only"] is not True
                or [manifest[k] for k in ("feed_ms", "upload_ms", "tail_ms")] != [20, 80, 360]):
            raise ValueError(f"{leg}: unexpected probe parameters")
        if builds.setdefault(leg[0], build) != build:
            raise ValueError(f"{leg}: binary changed mid-comparison")
        rows = probe.read_stages(path / "00-threads2.log", wire_only=True)
        if rows.keys() != names:
            raise ValueError(f"{leg}: incomplete WAV coverage")
        for row in rows.values():
            if row["anchors"]["feed_ticks"] <= previous_end:
                raise ValueError(f"{leg}: replayed or out-of-order probe")
            previous_end = row["anchors"]["event_ticks"]
        groups[leg[0]].append(rows)
    if builds["A"] == builds["B"]:
        raise ValueError("expected two distinct builds")
    stats = probe.report(groups)
    for label, runs in groups.items():
        residual = probe.summarize([r["release_reply_ms"] - r["worker_stop_ms"]
                                    for run in runs for r in run.values()])
        stats[label]["release_outside_worker_ms"] = residual
        print(f"{label} release outside worker P50/P90: {residual['p50']:.3f}/{residual['p90']:.3f} ms")
    checks = probe.compare(groups, stats, "A", "B")
    return {"builds": builds, "statistics": stats, "checks": checks, "passed": all(checks.values())}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("baseline", "candidate", "runtime", "model"):
        parser.add_argument("--" + name, type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--analyze", action="store_true", help="read four existing runs without rerunning")
    args = parser.parse_args()
    out = args.out.resolve()
    if not args.analyze:
        if not all([args.baseline, args.candidate, args.runtime, args.model]):
            parser.error("measurement requires --baseline --candidate --runtime --model")
        if out.drive.lower() != "c:":
            parser.error("use a new local C: output directory")
        out.mkdir(parents=True, exist_ok=False)
        measure(args, out)
    result = analyze(out)
    if not args.analyze:
        (out / "comparison.json").write_text(json.dumps(result, indent=2), encoding="utf-8")
    return int(not result["passed"])


if __name__ == "__main__":
    raise SystemExit(main())
