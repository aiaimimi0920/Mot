"""Local, isolated probes for TTS destination changes and cloud response integrity."""

import argparse
import base64
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import threading
import time

from probe_sherpa_bundle import ready
from probe_voice_access import require
from probe_voice_latency import call
from sherpa_children import private_daemon
from voice_controller import controller


@contextmanager
def daemon(exe, bundle):
    env = dict(os.environ, MOT_VOICE_DISABLE_HW_AUDIO="1",
               MOT_SHERPA_BUNDLE_DIR=str(bundle.resolve(strict=True)))
    for key in ("MOT_SHERPA_WORKER_EXE", "MOT_SHERPA_MODEL_DIR"):
        env.pop(key, None)
    with private_daemon(exe, env=env) as (client, proc):
        ready(client, proc)
        yield client


@contextmanager
def fixture(reply):
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            body = self.rfile.read(int(self.headers["Content-Length"]))
            status, data = reply(self.path, body)
            self.send_response(status)
            if status == 307:
                self.send_header("Location", "/unexpected")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            try:
                self.wfile.write(data)
            except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError):
                if status == 200 and len(data) < (1 << 20):
                    raise

    with HTTPServer(("127.0.0.1", 0), Handler) as server:
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}"
        finally:
            server.shutdown()
            thread.join()


def wait_idle(client, seq, timeout=5):
    deadline = time.monotonic() + timeout
    while True:
        status = call(client, f"status?since_seq={seq}")
        if not status["tts_speaking"] or time.monotonic() > deadline:
            return status
        time.sleep(0.02)


def tts_switch(client, wav, hold):
    entered, release = threading.Event(), threading.Event()
    calls = []
    old = "/old/audio/speech"
    new = "/next/audio/speech"
    text = "这是切换服务之前提交的第一句测试文本。这是只允许原服务接收的第二句测试文本。"

    def reply(path, body):
        calls.append((path, json.loads(body)["input"]))
        if len(calls) == hold:
            entered.set()
            if not release.wait(8):
                return 408, b""
        return 200, wav

    with fixture(reply) as url:
        call(client, "config", {"tts": {"provider": "cloud", "cloud_base_url": url + "/old"}})
        try:
            job = call(client, "tts/speak", {"text": text})
            require(len(job["clauses"]) == 2 and entered.wait(5), "missing expected TTS clause")
            seq = call(client, "config", {"tts": {"cloud_base_url": url + "/next"}})["latest_seq"]
            idle = not wait_idle(client, seq, 1)["tts_speaking"]
        finally:
            release.set()
        require(not wait_idle(client, seq)["tts_speaking"], "old playback did not retire")
        fresh = "这是一条新的回复。"
        call(client, "tts/speak", {"text": fresh, "interrupt": False})
        state = wait_idle(client, seq)
        events = [e for e in state["events"] if e["kind"].startswith("tts_") or e["kind"] == "error"]
        print(f"held={hold} idle_before_return={idle} destinations={[p for p, _ in calls]} "
              f"events={[e['kind'] for e in events]}")
        require(idle and not state["tts_speaking"], "canceled synthesis still holds the speaker")
        require(calls == [(old, clause) for clause in job["clauses"][:hold]] + [(new, fresh)],
                "old reply crossed TTS destinations")
        delivered = [(e["kind"], e.get("text")) for e in events if e["kind"] != "tts_interrupted"]
        require(delivered == [("tts_started", fresh), ("tts_finished", fresh)],
                "stale playback or missing fresh reply")


def response_checks(client, wav):
    calls = []
    transcript = b'{"text":"fixture","choices":[{"message":{"content":"fixture"}}]}'

    def reply(path, body):
        calls.append(path)
        data = wav if path.endswith("/speech") else transcript
        if path.startswith("/redirect/"):
            return 307, data
        if path.startswith("/large/"):
            limit = 16 << 20 if data is wav else 1 << 20
            return 200, data.ljust(limit + 1, b" ")
        if path.startswith("/truncated/"):
            return 200, data[:48]
        return 200, data

    failures = []
    with fixture(reply) as url:
        for style, suffix in (("audio_transcriptions", "audio/transcriptions"),
                              ("chat_completions_audio", "chat/completions"), ("tts", "audio/speech")):
            tts = style == "tts"
            for case in ["redirect", "large", "ok"] + (["truncated"] if tts else []):
                cfg = {"provider": "cloud", "cloud_base_url": f"{url}/{case}"}
                if not tts:
                    cfg["cloud_api_style"] = style
                call(client, "config", {"tts" if tts else "asr": cfg})
                count = len(calls)
                before = call(client, "status")["total_utterances"]
                try:
                    result = (call(client, "tts/synthesize", {"text": "测试"}) if tts else
                              call(client, "inject_wav", {"wav_base64": base64.b64encode(wav).decode()}))
                except RuntimeError as e:
                    if case == "ok" or not ("cloud_" in str(e) or (
                            case == "truncated" and "wav_i16_read_error: truncated PCM payload" in str(e))):
                        raise
                else:
                    if case != "ok":
                        failures.append((style, case))
                    elif tts:
                        require(base64.b64decode(result["wav_base64"]) == wav, "changed WAV")
                    else:
                        require(result["text"] == "fixture", "incorrect transcript")
                after = call(client, "status")["total_utterances"]
                require(calls[count:] == [f"/{case}/{suffix}"], "redirect followed or duplicate request")
                if after != before + int(not tts and case == "ok"):
                    failures.append((style, case, "committed"))
    require(not failures, f"invalid cloud responses accepted: {failures}")
    print("PASS both STT styles and TTS: redirects, oversize, positive controls and truncated WAV")


def fallback_checks(client, wav):
    calls = []

    def redirect(path, body):
        calls.append(path)
        return 307, wav if path.endswith("/speech") else b'{"text":"unexpected"}'

    with fixture(redirect) as url, controller(client) as epoch:
        route = {"provider": "auto", "cloud_base_url": url + "/v1"}
        call(client, "config", {"asr": dict(route, cloud_api_style="audio_transcriptions"),
                                "tts": route})
        before = call(client, "mode", {"mode": "dual", "controller_epoch": epoch})
        try:
            result = call(client, "inject_wav", {"mode": "vad", "wav_base64": base64.b64encode(wav).decode()})
            state = call(client, f"status?since_seq={before['latest_seq']}")
            finals = [e["text"] for e in state["events"] if e["kind"] == "asr_final"]
            require(result["asr_engine"].startswith("sherpa-onnx/") and finals == ["你准备好了吗"],
                    "auto did not deliver exactly one real local final")
        finally:
            call(client, "mode", {"mode": "off"})
        tts = call(client, "tts/synthesize", {"text": "这是本机回退验证。"})
        require(tts["engine"].startswith("windows-tts/") and tts["duration_ms"] > 0,
                "auto did not synthesize locally")
        require(calls == ["/v1/audio/transcriptions", "/v1/audio/speech"], "unexpected upload retry")
    print("PASS auto: one attempt each, real Sherpa and Windows TTS fallback")


def slow_response(client, wav):
    stop = threading.Event()
    requests = []

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            requests.append(self.path)
            self.rfile.read(int(self.headers["Content-Length"]))
            data = b'{"text":"late"}' + b" " * 30
            self.send_response(200)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            try:
                self.wfile.write(data[:-30])
                for _ in range(30):
                    if stop.wait(.5):
                        return
                    self.wfile.write(b" ")
            except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError):
                return

    with HTTPServer(("127.0.0.1", 0), Handler) as server:
        call(client, "config", {"asr": {"provider": "cloud", "cloud_api_style": "audio_transcriptions",
             "cloud_base_url": f"http://127.0.0.1:{server.server_port}/v1"}})
        before = call(client, "status")["total_utterances"]
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        start = time.monotonic()
        try:
            call(client, "inject_wav", {"wav_base64": base64.b64encode(wav).decode()})
        except RuntimeError as e:
            elapsed = time.monotonic() - start
            require("cloud_stt_read_failed" in str(e) and 9 <= elapsed < 12,
                    f"unexpected result at {elapsed:.2f}s: {e}")
        else:
            raise RuntimeError("slow cloud response outlived PTT budget")
        finally:
            stop.set()
            server.shutdown()
            thread.join()
    require(requests == ["/v1/audio/transcriptions"]
            and call(client, "status")["total_utterances"] == before, "slow reply was retried or committed")
    print(f"PASS slow STT response stopped at {elapsed:.2f}s, no retry or final")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--bundle", type=Path, required=True)
    parser.add_argument("--case", choices=["switch", "responses", "fallback", "slow"])
    args = parser.parse_args()
    sample = (Path(__file__).parent / "fixtures/ptt-first-partial/frames-80.wav").read_bytes()
    with daemon(args.exe, args.bundle) as client:
        if args.case in (None, "switch"):
            for hold in (1, 2):
                tts_switch(client, sample, hold)
        if args.case in (None, "responses"):
            response_checks(client, sample)
        if args.case in (None, "fallback"):
            fallback_checks(client, sample)
        if args.case in (None, "slow"):
            slow_response(client, sample)
    print("PASS", args.case or "voice cloud route and response checks")
