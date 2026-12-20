"""Play local test sentences on the default Windows output; no microphone or PCM recording.

Run with other audio paused. Compares the same output endpoint while alternating
binaries. Peak detection includes WASAPI/IPC latency, not physical speaker latency.
"""

import argparse
from contextlib import ExitStack, contextmanager
import os
from pathlib import Path
from queue import Empty, Full, Queue
import subprocess
from threading import Thread
from time import perf_counter

from probe_voice_latency import call, report, sidecar


PEAK = 0.002
STOP_OBSERVATION_S = 3.2


@contextmanager
def loopback(exe):
    with subprocess.Popen(
        [str(exe.resolve(strict=True))], stdin=subprocess.PIPE,
        stdout=subprocess.PIPE, text=True, creationflags=subprocess.CREATE_NO_WINDOW,
    ) as proc:
        packets = Queue(maxsize=256)

        def read():
            for line in proc.stdout:
                now = perf_counter()
                if line.strip() == "ready":
                    item = None
                else:
                    elapsed, peak = line.split()
                    item = now, int(elapsed) / 1000, float(peak)
                try:
                    packets.put_nowait(item)
                except Full:
                    return

        Thread(target=read, daemon=True).start()
        try:
            if packets.get(timeout=5) is not None:
                raise RuntimeError("loopback probe did not become ready")
            yield packets
        finally:
            if proc.poll() is None:
                proc.stdin.write("\n")
                proc.stdin.flush()
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    raise
            if proc.returncode != 0:
                raise RuntimeError(f"loopback probe exited with {proc.returncode}")


def next_peak(packets, timeout):
    try:
        packet = packets.get(timeout=max(0, timeout))
    except Empty:
        return None
    return packet if packet[2] >= PEAK else None


def quiet(packets, seconds):
    deadline = perf_counter() + seconds
    while perf_counter() < deadline:
        if next_peak(packets, deadline - perf_counter()):
            raise RuntimeError("unexpected output signal: pause other applications' audio")


def play(client, packets, text, *, single_clause=False, cancel=False):
    quiet(packets, 0.20)
    seq = call(client, "status")["latest_seq"]
    requested = perf_counter()
    reply = call(client, "tts/speak", {"text": text, "interrupt": True})
    num_clauses = len(reply["clauses"])
    if (single_clause and num_clauses != 1) or (not single_clause and num_clauses < 2):
        raise RuntimeError(f"unexpected number of test clauses: {num_clauses}")
    active = []
    started = None
    stopped = None
    terminal = None
    deadline = requested + 12
    while perf_counter() < deadline:
        packet = next_peak(packets, 0.015)
        if packet:
            active.append(packet)
            if cancel and stopped is None:
                stopped = perf_counter()
                if not call(client, "tts/stop", {})["was_speaking"]:
                    raise RuntimeError("stop did not interrupt active speech")
        status = call(client, f"status?since_seq={seq}")
        seq = status["latest_seq"]
        for event in status["events"]:
            kind = event["kind"]
            if kind == "error":
                raise RuntimeError(event["detail"])
            if event["text"] == reply["sanitized_text"]:
                if kind == "tts_started":
                    started = event["latency_ms"]
                if kind in ("tts_interrupted", "tts_finished"):
                    terminal = terminal or (kind, perf_counter(), event["latency_ms"])
        if terminal and perf_counter() - terminal[1] > (STOP_OBSERVATION_S if cancel else 0.2):
            break
    expected = "tts_interrupted" if cancel else "tts_finished"
    if not terminal or terminal[0] != expected or started is None or not active:
        raise RuntimeError(f"expected {expected} plus detected output; got {terminal}")
    onset = (active[0][0] - requested) * 1000
    if cancel:
        tail = max(0, (active[-1][0] - stopped) * 1000)
        if tail > 150:
            raise RuntimeError(f"continued output {tail:.1f} ms after stop")
        return tail
    if len(active) < 2:
        raise RuntimeError("missing speech output")
    offsets = [packet[1] for packet in active]
    longest_gap = max(b - a for a, b in zip(offsets, offsets[1:]))
    return started, onset, offsets[-1] - offsets[0], longest_gap, terminal[2]


def compare(before, after, packets, trials, single_clause, fresh_text):
    clients = (before, after)
    texts = (
        "收到，马上过去。",
        "我已经检查过左边的房间。",
        "请跟着路上的蓝色标记往前走。",
    ) if single_clause else (
        "我已经检查过左边的房间。接下来沿着墙走，注意脚下的台阶。",
        "我找到出去的路了。请跟着路上的蓝色标记往前走。",
        "钥匙就在书桌上。拿起钥匙以后，从右边的门离开。",
    )
    pairs = []
    for trial in range(trials):
        result = [None, None]
        text = texts[trial % len(texts)]
        if fresh_text:
            text = f"{trial + 1}号队员，{text}"
        for side in (trial % 2, (trial + 1) % 2):
            result[side] = play(clients[side], packets, text, single_clause=single_clause)
        pairs.append(result)
        print(f"trial {trial + 1} (ready, onset, active span, longest gap, TTS finish): {result}", flush=True)
    for i, label in enumerate((
        "WAV ready", "WASAPI onset", "active span", "longest interval between active packets", "TTS finish"
    )):
        report(label, [(a[i], b[i]) for a, b in pairs])
    for side, name in enumerate(("before", "after")):
        tails = [play(clients[side], packets, text, single_clause=single_clause, cancel=True) for text in texts]
        print(f"{name}: 3 interruptions, output tail ms: {tails}; "
              f"checked {STOP_OBSERVATION_S} s after each", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("loopback", type=Path)
    parser.add_argument("--trials", type=int, default=9, choices=range(2, 31), metavar="2..30")
    parser.add_argument("--single-clause", action="store_true", help="measure single-clause replies")
    parser.add_argument("--fresh-text", action="store_true", help="use an uncached first clause in each trial")
    parser.add_argument("--phase-log", type=Path, help="save candidate stderr with first-output timings")
    args = parser.parse_args()
    for key in ("MOT_VOICE_DISABLE_HW_AUDIO", "MOT_VOICE_SILENT_SPEAKER"):
        if key in os.environ:
            raise SystemExit(f"unset {key} before actual playback testing")
    os.environ["MOT_VOICE_DISABLE_HW_MIC"] = "1"
    with ExitStack() as stack:
        baseline = stack.enter_context(sidecar(args.before))
        stderr = stack.enter_context(args.phase_log.open("w", encoding="utf-8")) if args.phase_log else None
        env = dict(os.environ, MOT_VOICE_TRACE_OUTPUT="1") if stderr else None
        candidate = stack.enter_context(sidecar(args.after, stderr=stderr, env=env))
        packets = stack.enter_context(loopback(args.loopback))
        compare(baseline, candidate, packets, args.trials, args.single_clause, args.fresh_text)
