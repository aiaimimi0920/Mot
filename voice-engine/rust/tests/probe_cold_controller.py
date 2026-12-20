"""Time a real cold VAD capture without connecting to the worker or a public API."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, contextmanager
import ctypes as ct
from ctypes import wintypes as w
import hashlib
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import secrets
import threading
import time

from probe_first_partial import digest, summarize
from probe_sherpa_bundle import MODEL, VERSION
from probe_sherpa_startup import wait_for_status
from probe_voice_access import require
from probe_voice_consent import recordings
from probe_voice_latency import call
from sherpa_children import private_daemon, worker
from voice_controller import controller


# WAV part captured from all six pre-change auto requests for frames-80.wav.
EXPECTED_UPLOAD = "ffc20e76399416865d945f2101a1512c9e6abb6396cd8bc4cad0ed9d46412134"

tcp_table = ct.WinDLL("iphlpapi").GetTcpTable2
tcp_table.argtypes = [ct.c_void_p, ct.POINTER(w.ULONG), w.BOOL]
tcp_table.restype = w.DWORD


def listening(pid):
    """Observe the IPv4 loopback LISTEN row. Don't perturb cold launch with a TCP probe."""
    size = w.ULONG(64 * 1024)
    for _ in range(3):
        require(4 <= size.value <= 16 << 20, "invalid TCP table size")
        words = (w.DWORD * ((size.value + 3) // 4))()
        code = tcp_table(words, ct.byref(size), False)
        if code == 122:  # ERROR_INSUFFICIENT_BUFFER
            continue
        if code:
            raise ct.WinError(code)
        # MIB_TCPROW2: state, local address/port, remote address/port, PID, offload.
        require(words[0] * 7 + 1 <= len(words), "invalid TCP table")
        return any(words[i] == 2 and words[i+1] == 0x0100007f and words[i+5] == pid
                   for i in range(1, 1 + words[0] * 7, 7))
    raise RuntimeError("TCP table changed repeatedly")


@contextmanager
def cloud_fixture(route):
    uploads = []

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            data = self.rfile.read(int(self.headers["Content-Length"]))
            offset = data.index(b"RIFF")
            length = int.from_bytes(data[offset+4:offset+8], "little") + 8
            if self.path != "/v1/audio/transcriptions" or not 44 < length <= len(data) - offset:
                self.send_error(400)
                return
            uploads.append((time.perf_counter(), hashlib.sha256(data[offset:offset+length]).hexdigest()))
            body = b'{"text":"cloud-fixture"}'
            self.send_response(503 if route == "fallback" else 200)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    with HTTPServer(("127.0.0.1", 0), Handler) as server:
        thread = threading.Thread(target=server.serve_forever, args=(.05,))
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}/v1", uploads
        finally:
            server.shutdown()
            thread.join()


def inject(peer, audio):
    start = time.perf_counter()
    result = call(peer, "inject_wav", audio)
    return start, time.perf_counter(), result


def measure(client, proc, args, route, url, uploads, started, audio):
    initial = wait_for_status(client, proc, lambda _: True, 5)
    http = time.perf_counter()
    require(initial["sherpa_verified_bundle"] == VERSION and not initial["sherpa_ready"]
            and initial["interaction_mode"] == "off", "missing pinned cold start")
    pid = worker(proc, args.bundle)
    with controller(client) as epoch, closing(HTTPConnection("127.0.0.1", client.port, timeout=20)) as peer:
        peer.voice_admin_token = client.voice_admin_token
        provider = "local" if route == "local" else "auto"
        call(client, "config", {"asr": {"provider": provider, "cloud_base_url": url}})
        state = call(client, "mode", {"mode": "dual", "controller_epoch": epoch})
        label = "local-sherpa/not-ready" if route == "local" else "cloud-openai/whisper-1"
        require(state["active_asr_route"] == label and not state["sherpa_ready"]
                and not listening(pid), "wrong route or missed cold overlap")
        bound = ready = vad = None
        reply_while_cold = False
        with ThreadPoolExecutor(max_workers=1) as pool:
            pending = pool.submit(inject, peer, audio)
            while True:
                if bound is None and listening(pid):
                    bound = time.perf_counter()
                state = call(client, "status")
                now = time.perf_counter()
                if state["sherpa_ready"] and ready is None:
                    ready = now
                if vad is None and any(e["kind"] == "vad_started" for e in state["events"]):
                    vad = now
                if pending.done():
                    begin, end, result = pending.result()
                    if bound is None and not listening(pid):
                        reply_while_cold = True
                    if bound and ready and vad:
                        break
                require(now - started < 25 and proc.poll() is None, "missing startup or capture event")
                time.sleep(.025)
        require(worker(proc, args.bundle) == pid and state["sherpa_verified_bundle"] == VERSION
                and not state["mic_hw_active"], "worker replaced or hardware capture enabled")
        call(client, "mode", {"mode": "off"})
    require(len(uploads) == (0 if route == "local" else 1), "unexpected cloud request count")
    expected = (("cloud-fixture", "cloud-openai/whisper-1") if route == "auto"
                else ("你准备好了吗", "sherpa-onnx/" + MODEL))
    require((result["text"], result["asr_engine"]) == expected
            and state["total_utterances"] == 1 and not state["capturing"]
            and [e["text"] for e in state["events"] if e["kind"] == "asr_final"] == [expected[0]],
            f"{route}: unexpected VAD or duplicate delivery: {result['text']!r}")
    ms = lambda t: round(t * 1000, 3)
    row = {"route": route, "http_ms": ms(http-started), "listen_ms": ms(bound-started),
           "ready_ms": ms(ready-started), "begin_ms": ms(begin-started),
           "vad_ms": ms(vad-begin), "reply_ms": ms(end-begin),
           "reply_before_listen": reply_while_cold}
    if uploads:
        row.update(upload_ms=ms(uploads[0][0]-begin), wav_sha256=uploads[0][1])
    return row


def cancel_during_boot(client, proc, bundle, audio):
    initial = wait_for_status(client, proc, lambda _: True, 5)
    pid = worker(proc, bundle)
    require(initial["sherpa_verified_bundle"] == VERSION and not listening(pid), "missed cold start")
    with controller(client) as epoch, closing(HTTPConnection("127.0.0.1", client.port, timeout=20)) as peer:
        peer.voice_admin_token = client.voice_admin_token
        call(client, "mode", {"mode": "dual", "controller_epoch": epoch})
        with ThreadPoolExecutor(max_workers=1) as pool:
            pending = pool.submit(inject, peer, audio)
            wait_for_status(client, proc, lambda s: s["capturing"], .5)
            # Give the virtual 20 ms frames time to drain into the local final wait.
            time.sleep(.2)
            require(not pending.done() and not listening(pid), "no pending local final")
            start = time.perf_counter()
            call(client, "mode", {"mode": "off"})
            call(client, "mode", {"mode": "ptt", "controller_epoch": epoch})
            capture = {"capture_id": secrets.token_hex(16), "controller_epoch": epoch}
            call(client, "ptt/start", capture)
            wait_for_status(client, proc, lambda s: any(
                e["kind"] == "ptt_started" and e["capture_id"] == capture["capture_id"]
                for e in s["events"]), .5)
            elapsed = (time.perf_counter() - start) * 1000
            require(elapsed < 500 and not listening(pid) and not pending.result(timeout=1)[2]["text"],
                    "canceled cold request blocked replacement or delivered text")
            call(client, "ptt/cancel", capture)
            wait_for_status(client, proc, lambda s: not s["capturing"], .5)
        final = wait_for_status(client, proc, lambda s: s["sherpa_ready"], 20)
        require(worker(proc, bundle) == pid and not final["total_utterances"]
                and not any(e["kind"] in ("asr_partial", "asr_final", "error") for e in final["events"]),
                "worker restarted or canceled audio reappeared")
        call(client, "mode", {"mode": "off"})
        return {"cancel_to_ptt_ms": round(elapsed, 3)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--bundle", type=lambda p: Path(p).resolve(strict=True), required=True)
    parser.add_argument("--trials", type=int, default=3)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--require-early", action="store_true")
    args = parser.parse_args()
    if args.trials < 1 or args.out.resolve().drive.lower() != "c:":
        parser.error("use positive trials and a new local C: output")
    env = dict(os.environ, MOT_SHERPA_BUNDLE_DIR=str(args.bundle), MOT_VOICE_DISABLE_HW_AUDIO="1")
    for key in ("MOT_SHERPA_WORKER_EXE", "MOT_SHERPA_MODEL_DIR"):
        env.pop(key, None)
    _, audio = recordings()
    routes = ["local", "auto", "fallback"]
    rows = []
    with args.out.open("x", encoding="utf-8") as log:
        print(json.dumps({"exe_sha256": digest(args.exe), "trials": args.trials}), file=log)
        for i in range(args.trials):
            for route in routes[i % 3:] + routes[:i % 3]:
                with cloud_fixture(route) as (url, uploads):
                    started = time.perf_counter()
                    with private_daemon(args.exe, env=env) as (client, proc):
                        row = measure(client, proc, args, route, url, uploads, started, audio)
                rows.append(row)
                print(json.dumps(row), file=log, flush=True)
                print(json.dumps(row), flush=True)
        require({r["wav_sha256"] for r in rows if "wav_sha256" in r} == {EXPECTED_UPLOAD},
                "cloud PCM changed from baseline")
        for route in routes:
            group = [r for r in rows if r["route"] == route]
            summary = {k: summarize([r[k] for r in group]) for k in group[0] if k.endswith("_ms")}
            print(route, json.dumps(summary), flush=True)
        if args.require_early:
            require(all(r["reply_before_listen"] for r in rows if r["route"] == "auto"),
                    "auto reply still waited for local preview")
            require(all(r["vad_ms"] < 500 for r in rows), "cold capture admission exceeded 500ms")
            require(all(r["upload_ms"] < 500 for r in rows if "upload_ms" in r),
                    "cloud request waited for local preview")
            with private_daemon(args.exe, env=env) as (client, proc):
                cancel = cancel_during_boot(client, proc, args.bundle, audio)
            print(json.dumps(cancel), file=log)
            print(json.dumps(cancel), flush=True)


if __name__ == "__main__":
    main()
