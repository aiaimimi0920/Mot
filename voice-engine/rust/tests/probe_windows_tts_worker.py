"""Pair Windows TTS workers directly: System.Speech, reply framing and raw WAV pipe I/O."""

import argparse
from contextlib import contextmanager
from hashlib import sha256
import json
from pathlib import Path
from queue import Queue
import subprocess
from threading import Thread
from time import perf_counter_ns

from probe_voice_latency import report


MAX_HEADER = 16 * 1024
MAX_WAV = 18 * 1024 * 1024
LOCATIONS = "东 南 西 北 左 右 前 后 上 下 里 外".split()


@contextmanager
def worker(script):
    with subprocess.Popen(
        ["powershell.exe", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
         "-File", str(script.resolve(strict=True)), "-Measure"],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, creationflags=subprocess.CREATE_NO_WINDOW,
    ) as proc:
        replies = Queue()

        def read_frames():
            try:
                while True:
                    raw = proc.stdout.readline(MAX_HEADER)
                    at_header = perf_counter_ns()
                    if not raw.endswith(b"\n"):
                        raise RuntimeError("missing or oversized worker reply header")
                    header = json.loads(raw)
                    size = header.get("wav_len", 0)
                    if not isinstance(size, int) or not 0 <= size <= MAX_WAV:
                        raise RuntimeError("invalid worker WAV length")
                    wav = proc.stdout.read(size)
                    at_wav = perf_counter_ns()
                    if len(wav) != size:
                        raise RuntimeError("truncated worker WAV")
                    replies.put((header, wav, at_header, at_wav))
            except Exception as error:
                replies.put(error)

        def next_reply(timeout):
            item = replies.get(timeout=timeout)
            if isinstance(item, Exception):
                raise item
            return item

        Thread(target=read_frames, daemon=True).start()
        try:
            ready, _, _, _ = next_reply(8)
            if not ready["ok"] or not ready["ready"]:
                raise RuntimeError("worker did not become ready")
            request_id = 0

            def request(text, rate=0):
                nonlocal request_id
                request_id += 1
                wire = json.dumps({"id": request_id, "text": text, "rate": rate, "voice_hint": ""},
                                  ensure_ascii=False).encode("utf-8") + b"\n"
                started = perf_counter_ns()
                proc.stdin.write(wire)
                proc.stdin.flush()
                header, wav, at_header, at_wav = next_reply(15)
                if header.get("id") != request_id:
                    raise RuntimeError("worker reply ID mismatch")
                if not header["ok"]:
                    if wav:
                        raise RuntimeError("failed request returned WAV")
                    return header, None, None
                if not (wav.startswith(b"RIFF") and wav[8:12] == b"WAVE"):
                    raise RuntimeError("invalid worker WAV")
                timings = header["timing_ms"]
                elapsed = (at_wav - started) / 1_000_000
                timings["total"] = elapsed
                timings["framing_ipc"] = elapsed - sum(timings[key] for key in ("setup", "speak", "detach"))
                timings["after_header"] = (at_wav - at_header) / 1_000_000
                return header, sha256(wav).hexdigest(), timings

            yield request
        finally:
            proc.stdin.close()
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=5)


def compare(before, after, trials):
    workers = (before, after)
    for run in workers:
        if run("本地语音测试预热。")[2] is None:
            raise RuntimeError("worker warm-up failed")
        if run("错误语速测试。", rate=99)[0]["ok"]:
            raise RuntimeError("invalid rate was accepted")

    for label, sentence in (
        ("short", "请检查{}边的房间。"),
        ("long", "我已经检查了{}边的通道，没有发现陷阱。等我找到出口以后，"
                 "请你记住这里的路线，不要走进右边的死胡同。接下来请沿着墙往前走。"),
    ):
        pairs = []
        sizes = []
        for trial in range(trials):
            results = [None, None]
            for side in (trial % 2, (trial + 1) % 2):
                text = sentence.format(LOCATIONS[trial % len(LOCATIONS)])
                results[side] = workers[side](text, rate=(trial % 3) - 1)
            (a, wav_a, ta), (b, wav_b, tb) = results
            if ta is None or tb is None or (a["voice"], wav_a) != (b["voice"], wav_b):
                raise RuntimeError(f"{label} trial {trial + 1}: WAV or voice mismatch")
            pairs.append((ta, tb))
            sizes.append(a["wav_len"])
        print(f"{label} {trials}/{trials} identical WAVs, {min(sizes)}–{max(sizes)} bytes")
        for key in ("setup", "speak", "detach", "framing_ipc", "after_header", "total"):
            report(f"{label} {key}", [(a[key], b[key]) for a, b in pairs])

    for large, text in (
        (True, "请沿着右边的墙继续向前走，到达路口以后停一下。等我确认路线以后再往前走。" * 10),
        (False, "测试完成。"),
    ):
        a, wav_a, _ = before(text)
        b, wav_b, _ = after(text)
        if (not a["ok"] or not b["ok"] or (a["voice"], wav_a) != (b["voice"], wav_b)
                or (a["wav_len"] > 1024 * 1024) != large):
            raise RuntimeError("large-to-small worker WAV changed")
    print("Large-to-small WAV and invalid-rate recovery passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--trials", type=int, default=12, choices=range(2, 41), metavar="2..40")
    args = parser.parse_args()
    with worker(args.before) as before, worker(args.after) as after:
        compare(before, after, args.trials)
