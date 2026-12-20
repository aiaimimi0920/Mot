"""Reproduce the Windows real-Sherpa first-partial breakdown, without microphone/UI."""

import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import re
import statistics
import subprocess

from compare_ptt_tail import read_run

TEST = "engine::ptt_probe::paced_real_sherpa_release_to_final_event"
METRICS = (
    "input_accumulation_ms", "model_first_result_ms", "result_to_event_ms",
    "first_partial_ms", "result_to_receive_ms", "receive_to_event_ms",
    "decode_total_ms", "worker_stop_ms", "release_reply_ms", "release_event_ms",
)


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def probe_scope(child):
    from sherpa_children import probe_job
    return probe_job(child)


def run_probe(command, env, log):
    # Cancel only the private Job, not a PID tree containing historical children.
    with subprocess.Popen(command, env=env, stdout=log, stderr=subprocess.STDOUT,
                          creationflags=subprocess.CREATE_NO_WINDOW) as child:
        with probe_scope(child):
            code = child.wait(timeout=600)
            if code:
                raise subprocess.CalledProcessError(code, command)


def summarize(values):
    values = sorted(values)
    if not values:
        raise ValueError("no measurements (missing is not zero)")
    return {"n": len(values), "p50": statistics.median(values),
            "p90": values[math.ceil(.9 * len(values)) - 1]}


def check_live_window(where, t):
    # Older frozen logs predate explicit release observations. New probes
    # preserve all three boundaries, including for unsuccessful live trials.
    markers = ("release_ticks", "tail_ticks", "stop_ticks")
    if not any(k in t for k in markers):
        return
    times = [t["feed_ticks"], *(t.get(k) for k in markers)]
    if any(type(x) is not int for x in times) or times != sorted(times):
        raise ValueError(f"{where}: incomplete or reversed release anchors")
    _, release, tail, stop = times
    received = t.get("received_ticks")
    event = t.get("event_ticks")
    if type(received) is int and received >= release:
        phase = "stop read" if received >= stop else "tail poll" if received >= tail else "release queue"
        raise ValueError(f"{where}: no nonempty partial before release; first received in {phase}")
    if type(event) is int and event >= release:
        raise ValueError(f"{where}: first subtitle emitted after release")


def read_anchors(path):
    timings = {}
    pending = None
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.startswith("ptt_first_stages="):
            if pending is not None:
                raise ValueError(f"{path}: duplicate stages")
            pending = json.loads(line.split("=", 1)[1])
        elif match := re.match(r"(.+\.wav) reply_ms=", line):
            if pending is None or match[1] in timings:
                raise ValueError(f"{path}: missing or repeated first-result stages")
            timings[match[1]] = pending
            pending = None
    if pending is not None:
        raise ValueError(f"{path}: trailing first-result stages")
    return timings


def read_stages(path, wire_only=False):
    timings = read_anchors(path)
    rows = read_run(path, require_feedback=True)
    if timings.keys() != rows.keys():
        raise ValueError(f"{path}: incomplete first-result stages")
    result = {}
    for name, row in rows.items():
        t = timings[name]
        if t["clock"] != "QueryPerformanceCounter" or t["frequency"] <= 0:
            raise ValueError(f"{path}/{name}: invalid engine clock")
        check_live_window(f"{path}/{name}", t)
        if t.get("received_ticks") is None:
            raise ValueError(f"{path}/{name}: no nonempty partial received")
        if t.get("event_ticks") is None:
            raise ValueError(f"{path}/{name}: nonempty partial received but no live subtitle emitted")
        base_anchors = [t["feed_ticks"], t["received_ticks"], t["event_ticks"]]
        if any(type(x) is not int for x in base_anchors) or base_anchors != sorted(base_anchors):
            raise ValueError(f"{path}/{name}: invalid engine timestamp order")
        def ms(end, start):
            return (end - start) * 1000 / t["frequency"]
        common = {
            "first_partial_ms": ms(t["event_ticks"], t["feed_ticks"]),
            "receive_to_event_ms": ms(t["event_ticks"], t["received_ticks"]),
            "worker_stop_ms": row[2],
            "release_reply_ms": row[3],
            "release_event_ms": row[4],
            "text": row[0], "first_text": row[5][1], "engine": row[1],
            "packets": row[6], "anchors": t,
        }
        if not common["first_text"] or common["packets"] is None:
            raise ValueError(f"{path}/{name}: missing first text/packet evidence")
        if wire_only:
            result[name] = common
            continue
        w = t["worker"]
        if (not w or w["clock"] != "QueryPerformanceCounter"
                or w["frequency"] != t["frequency"] or t["frequency"] <= 0):
            raise ValueError(f"{path}/{name}: missing or incompatible worker clock")
        anchors = [t["feed_ticks"], w["input_ticks"], w["decode_started_ticks"],
                   w["decode_finished_ticks"], w["result_ticks"],
                   t["received_ticks"], t["event_ticks"]]
        if any(type(x) is not int for x in anchors) or anchors != sorted(anchors):
            raise ValueError(f"{path}/{name}: invalid timestamp order")
        if w["text"] != row[5][1] or row[6] is None:
            raise ValueError(f"{path}/{name}: first text/packet evidence missing")
        if w["samples"] != (w["sequence"] + 1) * 1280:
            raise ValueError(f"{path}/{name}: 80 ms upload contract changed")
        result[name] = {
            **common,
            "input_accumulation_ms": ms(w["decode_started_ticks"], t["feed_ticks"]),
            "model_first_result_ms": ms(w["result_ticks"], w["decode_started_ticks"]),
            "result_to_event_ms": ms(t["event_ticks"], w["result_ticks"]),
            "result_to_receive_ms": ms(t["received_ticks"], w["result_ticks"]),
            "decode_total_ms": ms(w["decode_ticks"], 0),
            "input_audio_ms": w["samples"] / 16,
            "decode_calls": w["decode_calls"],
        }
    return result


def report(groups):
    output = {}
    for label, runs in groups.items():
        rows = [row for run in runs for row in run.values()]
        output[label] = {key: summarize([r[key] for r in rows])
                         for key in METRICS if key in rows[0]}
        print(f"{label}: {len(rows)} samples")
        for key, stats in output[label].items():
            print(f"  {key} P50/P90={stats['p50']:.3f}/{stats['p90']:.3f}")
    return output


def compare(groups, stats, baseline, candidate):
    old, new = groups[baseline], groups[candidate]
    if len(old) != len(new):
        raise ValueError("unbalanced comparison")
    pairs = []
    for a, b in zip(old, new):
        if a.keys() != b.keys():
            raise ValueError("fixture sets changed")
        pairs.extend((a[name], b[name]) for name in a)
    checks = {
        "same_final": all(a["text"] == b["text"] for a, b in pairs),
        "same_first_text": all(a["first_text"] == b["first_text"] for a, b in pairs),
        "same_engine": all(a["engine"] == b["engine"] for a, b in pairs),
        "same_packets": all(a["packets"] == b["packets"] for a, b in pairs),
        "first_p50_earlier": stats[candidate]["first_partial_ms"]["p50"]
                            < stats[baseline]["first_partial_ms"]["p50"],
        "first_p90_earlier": stats[candidate]["first_partial_ms"]["p90"]
                            < stats[baseline]["first_partial_ms"]["p90"],
        "release_reply_p90_not_worse": stats[candidate]["release_reply_ms"]["p90"]
                                     <= stats[baseline]["release_reply_ms"]["p90"],
    }
    if "input_audio_ms" in pairs[0][0]:
        checks["same_required_audio"] = all(a["input_audio_ms"] == b["input_audio_ms"] for a, b in pairs)
    print(json.dumps(checks, ensure_ascii=False))
    for a, b in pairs:
        if a["text"] != b["text"]:
            print(f"FINAL CHANGED: {a['text']!r} -> {b['text']!r}")
    return checks


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--test-exe", type=Path, required=True)
    parser.add_argument("--worker", type=Path, required=True)
    parser.add_argument("--runtime", type=Path, required=True, help="directory with the pinned DLLs")
    parser.add_argument("--model", type=Path, required=True)
    parser.add_argument("--wavs", type=Path, default=Path(__file__).parent / "fixtures/ptt-first-partial")
    parser.add_argument("--out", type=Path, required=True, help="new directory, never overwritten")
    parser.add_argument("--order", default="2,2", help="thread counts in run order, e.g. 2,1,1,2")
    parser.add_argument("--baseline", type=int, default=2)
    parser.add_argument("--candidate", type=int)
    parser.add_argument("--worker-tail-ms", type=int, default=0,
                        help="trace worker internal padding; 0 matches the pinned installed worker")
    parser.add_argument("--wire-only", action="store_true",
                        help="verify the unchanged installed worker, without internal model timestamps")
    args = parser.parse_args()
    order = [int(x) for x in args.order.split(",")]
    if not order or any(n not in (1, 2, 3, 4) for n in order):
        parser.error("--order supports thread counts 1..4")
    if not 0 <= args.worker_tail_ms <= 2000:
        parser.error("--worker-tail-ms must be in 0..2000")
    if args.candidate is not None and (args.baseline == args.candidate
            or order.count(args.baseline) == 0
            or order.count(args.baseline) != order.count(args.candidate)):
        parser.error("comparison requires distinct variants with equal nonzero run counts")
    for key in ("test_exe", "worker", "runtime", "model", "wavs", "out"):
        path = getattr(args, key).resolve()
        if path.drive.lower() != "c:":
            parser.error(f"{key} must stay on local C:")
        setattr(args, key, path)
    wavs = sorted(args.wavs.glob("*.wav"))
    if not wavs:
        parser.error("no WAV fixtures")
    inputs = [args.test_exe, args.worker, *sorted(args.runtime.glob("*.dll")),
              *sorted(args.model.glob("*.onnx")), args.model / "tokens.txt", *wavs]
    fingerprints = {str(p): digest(p) for p in inputs}
    args.out.mkdir(parents=True, exist_ok=False)
    manifest = {"order": order, "sha256": fingerprints, "sample_count": len(wavs),
                "tail_ms": 360, "feed_ms": 20, "upload_ms": 80,
                "worker_tail_ms": None if args.wire_only else args.worker_tail_ms,
                "wire_only": args.wire_only,
                "clock": "QueryPerformanceCounter", "quantiles": "P50 median; P90 nearest-rank"}
    (args.out / "manifest.json").write_text(json.dumps(manifest, indent=2), encoding="utf-8")
    env = os.environ.copy()
    # Model-type comparisons have their own harness and per-utterance checks.
    env.pop("MOT_PTT_PROBE_MODEL_TYPE", None)
    env.update(MOT_PTT_PROBE_WAV_DIR=str(args.wavs), MOT_PTT_PROBE_TAIL_MS="360",
               MOT_PTT_PROBE_FIRST_STAGES="1", MOT_SHERPA_WORKER_EXE=str(args.worker),
               MOT_PTT_PROBE_WORKER_TAIL_MS=str(args.worker_tail_ms),
               MOT_SHERPA_MODEL_DIR=str(args.model),
               PATH=str(args.runtime) + os.pathsep + env["PATH"])
    if args.wire_only:
        env.pop("MOT_PTT_PROBE_WORKER_TAIL_MS", None)
    groups = {}
    for index, threads in enumerate(order):
        env["MOT_PTT_PROBE_SHERPA_THREADS"] = str(threads)
        path = args.out / f"{index:02d}-threads{threads}.log"
        with path.open("w", encoding="utf-8", newline="\n") as log:
            run_probe([str(args.test_exe), TEST, "--ignored", "--exact", "--nocapture"], env, log)
        groups.setdefault(str(threads), []).append(read_stages(path, args.wire_only))
        print(f"completed {path.name}", flush=True)
    if fingerprints != {str(p): digest(p) for p in inputs}:
        raise ValueError("inputs changed during measurement")
    stats = report(groups)
    checks = None
    if args.candidate is not None:
        checks = compare(groups, stats, str(args.baseline), str(args.candidate))
    output = {"statistics": stats, "checks": checks, "runs": groups}
    (args.out / "results.json").write_text(json.dumps(output, ensure_ascii=False, indent=2), encoding="utf-8")
    return int(checks is not None and not all(checks.values()))


if __name__ == "__main__":
    raise SystemExit(main())
