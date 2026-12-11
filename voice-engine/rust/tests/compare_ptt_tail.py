"""Compare paired logs from paced_real_sherpa_release_to_final_event (with tail tracing)."""

import argparse
import json
import math
import re
import statistics
from pathlib import Path


def parse_feedback(path, value):
    ms, text = value["first_partial_ms"], value["first_partial_text"]
    def valid(t, s):
        return type(t) is int and t >= 0 and isinstance(s, str) and s.strip()
    if (ms, text) != (None, None) and not valid(ms, text):
        raise ValueError(f"{path}: invalid first partial")
    timeline = value.get("partials")
    if timeline is not None:
        if (any(not valid(t, s) for t, s in timeline)
                or any(a[0] > b[0] for a, b in zip(timeline, timeline[1:]))
                or (timeline[0] if timeline else [None, None]) != [ms, text]):
            raise ValueError(f"{path}: inconsistent partial timeline")
    return ms, text, timeline


def read_run(path, require_feedback=False):
    rows = {}
    final = stop = feedback = packets = None
    log = path.read_text(encoding="utf-8")
    if "test result: ok. 1 passed;" not in log:
        raise ValueError(f"{path}: incomplete or failed probe")
    for line in log.splitlines():
        if line.startswith("ptt_wire_final="):
            if final is not None:
                raise ValueError(f"{path}: duplicate wire final")
            final = json.loads(line.split("=", 1)[1])
        elif line.startswith("ptt_capture_packets="):
            if packets is not None:
                raise ValueError(f"{path}: duplicate packet count")
            packets = int(line.split("=", 1)[1])
            if packets < 1:
                raise ValueError(f"{path}: no recorded audio packets")
        elif line.startswith("ptt_phase stop_to_final_ms="):
            if stop is not None:
                raise ValueError(f"{path}: duplicate stop timing")
            stop = float(line.split("=", 1)[1])
        elif line.startswith("ptt_feedback="):
            if feedback is not None:
                raise ValueError(f"{path}: duplicate feedback")
            feedback = parse_feedback(path, json.loads(line.split("=", 1)[1]))
        elif m := re.fullmatch(r"(.+\.wav) reply_ms=([\d.]+) event_ms=([\d.]+) reply=(.+) event_seq=(\d+)", line):
            name, reply_ms, event_ms, reply, seq = m.groups()
            reply = json.loads(reply)
            if (not final or final != reply["text"] or stop is None or name in rows
                    or not reply["asr_engine"].startswith("sherpa-onnx/") or reply["event_seq"] != int(seq)):
                raise ValueError(f"{path}: {name} has no matching nonempty live final or unique timing")
            if require_feedback and feedback is None:
                raise ValueError(f"{path}: {name} has no feedback record")
            rows[name] = (final, reply["asr_engine"], stop, float(reply_ms), float(event_ms), feedback, packets)
            final = stop = feedback = packets = None
    if not rows or any(value is not None for value in (final, stop, feedback, packets)):
        raise ValueError(f"{path}: incomplete fixture results")
    return rows


def report(metric, paired_values):
    def summarize(values):
        return f"{statistics.median(values):.2f}/{sorted(values)[math.ceil(.9 * len(values)) - 1]:.2f}"
    old, new = zip(*paired_values)
    print(f"{metric} p50/p90 ms: {summarize(old)} -> {summarize(new)}; "
          f"faster={sum(b < a for a, b in zip(old, new))}/{len(old)}")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--baseline", type=Path, nargs="+", required=True)
    p.add_argument("--candidate", type=Path, nargs="+", required=True)
    p.add_argument("--first-partial", action="store_true", help="compare time to the same first partial text")
    args = p.parse_args()
    if len(args.baseline) != len(args.candidate):
        p.error("baseline and candidate require the same number of runs")
    pairs = []
    changed = 0
    names = None
    for a, b in zip(args.baseline, args.candidate):
        old, new = read_run(a, args.first_partial), read_run(b, args.first_partial)
        if old.keys() != new.keys() or (names is not None and names != old.keys()):
            raise ValueError("fixture sets differ")
        names = old.keys()
        for name, left in old.items():
            right = new[name]
            if left[1] != right[1]:
                raise ValueError(f"{name}: different engines")
            if left[0] != right[0]:
                changed += 1
                print(f"{a.name}/{b.name} {name}: {left[0]!r} -> {right[0]!r}")
            pairs.append((left, right))
    print(f"pairs={len(pairs)} text_changed={changed}")
    if all(a[6] is not None and b[6] is not None for a, b in pairs):
        print(f"capture audio packets: {sum(a[6] for a, _ in pairs)} -> {sum(b[6] for _, b in pairs)}")
    for i, metric in enumerate(("stop_to_final", "reply", "event"), start=2):
        report(metric, [(a[i], b[i]) for a, b in pairs])
    if args.first_partial:
        feedback = [(a[5], b[5]) for a, b in pairs]
        same = [(a[0], b[0]) for a, b in feedback if a[1] is not None and a[1] == b[1]]
        print(f"first_partial comparable={len(same)}/{len(pairs)}; "
              f"absent baseline/candidate={sum(a[0] is None for a, _ in feedback)}/"
              f"{sum(b[0] is None for _, b in feedback)}")
        if same:
            report("first_partial", same)
        timelines = [(a[2], b[2]) for a, b in feedback if a[2] is not None and b[2] is not None]
        if timelines:
            aligned = [(a, b) for a, b in timelines if [t for _, t in a] == [t for _, t in b]]
            times = [(x, y) for a, b in aligned for (x, _), (y, _) in zip(a, b)]
            print(f"identical partial sequences={len(aligned)}/{len(timelines)}; aligned events={len(times)}")
            if times:
                report("partial_event", times)
                deltas = sorted(y - x for x, y in times)
                print(f"paired partial delta p50/p90 ms: {statistics.median(deltas):.2f}/"
                      f"{deltas[math.ceil(.9 * len(deltas)) - 1]:.2f}")
    return int(changed > 0)


if __name__ == "__main__":
    raise SystemExit(main())
