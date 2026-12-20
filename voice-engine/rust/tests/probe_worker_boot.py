"""Measure process-cold pinned worker startup, without opening a second WebSocket."""

import argparse
import ctypes as ct
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import subprocess
import time

from probe_cold_controller import listening
from probe_first_partial import digest, summarize
from probe_sherpa_bundle import MODEL, VERSION, WORKER
from probe_sherpa_startup import wait_for_status
from probe_voice_access import require
from probe_voice_latency import call
import sherpa_children as win

clock = win.api("GetSystemTimePreciseAsFileTime", None, ct.POINTER(w.FILETIME))


def ticks(value):
    return (value.dwHighDateTime << 32) | value.dwLowDateTime


def now():
    timestamp = w.FILETIME()
    clock(ct.byref(timestamp))
    return ticks(timestamp)


def process(handle):
    fields = [w.FILETIME() for _ in range(4)]
    if not win.times(handle, *(ct.byref(f) for f in fields)):
        raise ct.WinError(ct.get_last_error())
    start, end, kernel, user = map(ticks, fields)
    return start, end, (kernel + user) / 10000


def observe(client, proc, bundle, row):
    status = wait_for_status(client, proc, lambda s: s["sherpa_verified_bundle"] == VERSION
                             or s["sherpa_warmup"] is not None, 5)
    require(status["interaction_mode"] == "off" and not status["mic_hw_active"], "unexpected audio")
    require(status["sherpa_verified_bundle"] == VERSION and not status["sherpa_ready"],
            "missed pinned cold worker")
    pid = win.worker(proc, bundle)
    handle = win.open_process(0x1000, False, pid)
    if not handle:
        raise ct.WinError(ct.get_last_error())
    try:
        parent = win.lifetime(int(proc._handle))[0]
        started, end, _ = process(handle)
        require(started >= parent and not end and win.worker(proc, bundle) == pid,
                "worker identity changed during boot")
        row["spawn_ms"] = (started - parent) / 10000
        bound = None
        last_check = now()
        require(not listening(pid), "missed cold worker before LISTEN")
        until = time.perf_counter() + 25
        while True:
            if bound is None:
                check = now()
                if listening(pid):
                    bound = now()
                    row["load_ms"] = (bound - started) / 10000
                    row["listen_window_ms"] = (bound - last_check) / 10000
                    row["load_cpu_ms"] = process(handle)[2]
                else:
                    last_check = check
            status = call(client, "status")
            observed = now()
            report = status["sherpa_warmup"]
            if report is not None:
                row["warmup_ms"] = report["elapsed_ms"]
                if report["failure"]:
                    row["failure"] = report["failure"]
                    row["observed_ms"] = (observed - parent) / 10000
                    row["exit_cpu_ms"] = process(handle)[2]
                    return
                if status["sherpa_ready"]:
                    require(bound is not None, "missed worker LISTEN transition")
                    require(status["sherpa_verified_bundle"] == VERSION and
                            status["sherpa_model_id"] == MODEL and win.worker(proc, bundle) == pid and
                            not process(handle)[1] and not status["mic_hw_active"] and
                            not status["total_utterances"], "unverified or replaced warm worker")
                    row["inference_observed_ms"] = (observed - bound) / 10000
                    row["ready_ms"] = (observed - parent) / 10000
                    return
            require(proc.poll() is None and time.perf_counter() < until, "no worker boot report")
            time.sleep(.025)
    finally:
        win.close(handle)


def trial(exe, bundle):
    env = dict(os.environ, MOT_SHERPA_BUNDLE_DIR=str(bundle), MOT_VOICE_DISABLE_HW_AUDIO="1")
    for key in ("MOT_SHERPA_WORKER_EXE", "MOT_SHERPA_MODEL_DIR"):
        env.pop(key, None)
    row = {"before": win.probe_load()}
    anchor, mono = now(), time.perf_counter()
    with win.private_daemon(exe, stderr=subprocess.DEVNULL, env=env) as (client, proc):
        observe(client, proc, bundle, row)
        elapsed = (now() - anchor) / 10000
        require(abs(elapsed - (time.perf_counter() - mono) * 1000) < 25, "wall clock moved")
    row["after"] = win.probe_load()
    return row


def report(rows):
    good = [r for r in rows if "failure" not in r]
    print("ready", len(good), "/", len(rows))
    for key in ("spawn_ms", "load_ms", "listen_window_ms", "load_cpu_ms", "inference_observed_ms", "ready_ms"):
        if good:
            print(key, summarize([r[key] for r in good]))
    return int(len(good) != len(rows))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--bundle", type=lambda p: Path(p).resolve(strict=True), required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--trials", type=int, default=5)
    args = parser.parse_args()
    if args.trials < 1 or any(p.resolve().drive.lower() != "c:" for p in (args.out, args.bundle, args.exe)):
        parser.error("use positive trials and local C: paths")
    header = {"daemon": digest(args.exe), "worker": digest(args.bundle / WORKER),
              "bundle": VERSION, "trials": args.trials}
    rows = []
    with args.out.open("x", encoding="utf-8") as log:
        print(json.dumps(header), file=log, flush=True)
        for _ in range(args.trials):
            row = trial(args.exe, args.bundle)
            rows.append(row)
            print(json.dumps(row), file=log, flush=True)
            print(json.dumps(row), flush=True)
    raise SystemExit(report(rows))
