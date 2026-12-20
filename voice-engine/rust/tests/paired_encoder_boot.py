"""Windows experiment: measure one worker with auto vs pinned Zipformer2 dispatch.

Cold observations include background load, even failures. They are NOT the
quiet, paced PTT gate. Never point a production daemon at the research worker.
"""

import argparse
import json
from pathlib import Path
import socket
import subprocess
import time

from paired_ptt_builds import ORDER, REFERENCE, fingerprints
from probe_first_partial import digest, summarize
from probe_sherpa_bundle import MODEL, WORKER


def local(path):
    if path.absolute().drive.lower() != "c:" or path.resolve().drive.lower() != "c:":
        raise ValueError("use local C: paths")
    return path.resolve()


def inputs(runtime, model):
    _, pinned = fingerprints(json.loads(REFERENCE.read_text(encoding="utf-8")))
    assets = {k: v for k, v in pinned.items() if not k.endswith(".wav") and k != WORKER}
    if len(assets) != 8 or model.name != MODEL:
        raise ValueError("expected the frozen Zipformer2 directory")
    paths = [*runtime.glob("*.dll"), *model.glob("*.onnx"), model / "tokens.txt"]
    if any(p.is_symlink() or local(p).parent != p.parent for p in paths):
        raise ValueError("unexpected linked asset")
    if {p.name: digest(p) for p in paths} != assets:
        raise ValueError("DLLs, ONNX or vocabulary differ from the frozen set")
    worker = runtime / WORKER
    if worker.is_symlink() or local(worker).parent != runtime:
        raise ValueError("unexpected linked worker")
    return {**assets, WORKER: digest(worker)}


def command(runtime, model, leg, port):
    cmd = [runtime / WORKER, "--mode", "sherpa-online", "--bind", f"127.0.0.1:{port}",
           "--model", MODEL, "--model-family", "transducer", "--tokens", model / "tokens.txt",
           "--encoder", model / "encoder.int8.onnx", "--decoder", model / "decoder.onnx",
           "--joiner", model / "joiner.int8.onnx", "--num-threads", "2",
           "--sample-rate-hz", "16000", "--enable-endpoint=false", "--online-tail-padding-ms", "0"]
    if leg.startswith("B"):
        cmd += ["--online-model-type", "zipformer2"]
    return cmd


def trial(runtime, model, leg):
    from probe_worker_boot import listening, now, process, win

    row = {"leg": leg, "before": win.probe_load()}
    # Match Mot's ephemeral allocation: the worker rejects port zero. If another
    # process wins the race, only this child's LISTEN row could count.
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    cmd = command(runtime, model, leg, port)
    anchor, mono = now(), time.perf_counter()
    with subprocess.Popen(cmd, cwd=runtime, stdin=subprocess.DEVNULL,
                          stdout=subprocess.DEVNULL, creationflags=subprocess.CREATE_NO_WINDOW) as child:
        try:
            handle = int(child._handle)
            started = process(handle)[0]
            last = started
            while True:
                check = now()
                bound = listening(child.pid)
                seen = now()
                if child.poll() is not None:
                    row["failure"] = f"worker_exit_{child.returncode}"
                    break
                if abs((seen - anchor) / 10000 - (time.perf_counter() - mono) * 1000) >= 25:
                    row["failure"] = "clock_drift"
                    break
                if time.perf_counter() - mono >= 15:
                    row["failure"] = "listen_not_observed_in_15s"
                    break
                if bound:
                    row.update(load_ms=(seen - started) / 10000, load_cpu_ms=process(handle)[2],
                               listen_window_ms=(seen - last) / 10000)
                    break
                last = check
                time.sleep(.025)
        finally:
            if child.poll() is None:
                child.kill()
            child.wait(timeout=5)
    row["after"] = win.probe_load()
    return row


def report(rows, cycles):
    if cycles < 1 or [r["leg"] for r in rows] != list(ORDER) * cycles:
        raise ValueError("incomplete or out-of-order cold comparison")
    if any("failure" in r for r in rows):
        raise ValueError("failed boot in comparison; inspect raw rows")
    results = {}
    for label in "AB":
        results[label] = {key: summarize([r[key] for r in rows if r["leg"][0] == label])
                          for key in ("load_ms", "load_cpu_ms", "listen_window_ms")}
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runtime", type=Path, required=True)
    parser.add_argument("--model", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--cycles", type=int, default=3)
    args = parser.parse_args()
    runtime, model, out = map(local, (args.runtime, args.model, args.out))
    if not 1 <= args.cycles <= 25:
        parser.error("use 1..25 ABBA cycles")
    pins = inputs(runtime, model)
    rows = []
    with out.open("x", encoding="utf-8") as log:
        print(json.dumps({"sha256": pins, "cycles": args.cycles}), file=log, flush=True)
        for leg in ORDER * args.cycles:
            row = trial(runtime, model, leg)
            rows.append(row)
            print(json.dumps(row), file=log, flush=True)
            print(row, flush=True)
        if inputs(runtime, model) != pins:
            raise ValueError("inputs changed during measurement")
        summary = report(rows, args.cycles)
        print(json.dumps({"summary": summary}), file=log)
        print(json.dumps(summary))


if __name__ == "__main__":
    main()
