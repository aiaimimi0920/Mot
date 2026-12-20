"""Revoke VAD while the first half of a two-utterance batch waits on STT."""

import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, nullcontext
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler, HTTPServer, ThreadingHTTPServer
import io
import json
import os
from pathlib import Path
import secrets
import threading
import time
import wave

from paired_ptt_builds import REFERENCE, fingerprints
from probe_first_partial import digest
from probe_sherpa_bundle import ready
from probe_voice_access import require
from probe_voice_latency import call
from sherpa_children import private_daemon
from voice_controller import controller


def recordings():
    wav = Path(__file__).parent / "fixtures/ptt-first-partial/frames-80.wav"
    _, pinned = fingerprints(json.loads(REFERENCE.read_text(encoding="utf-8")))
    require(digest(wav) == pinned[wav.name], "unexpected WAV fixture")
    combined = io.BytesIO()
    with wave.open(str(wav), "rb") as source, wave.open(combined, "wb") as target:
        target.setparams(source.getparams())
        segment = source.readframes(source.getnframes())
        silence = bytes(source.getsampwidth() * source.getnchannels() * source.getframerate() * 2)
        target.writeframes(segment + silence + segment)
    return [{"mode": "vad", "wav_base64": base64.b64encode(raw).decode()}
            for raw in (combined.getvalue(), wav.read_bytes())]


def replace_while_waiting(client, epoch, pending, seq):
    capture = {"capture_id": secrets.token_hex(16), "controller_epoch": epoch}
    start = time.perf_counter()
    call(client, "ptt/start", capture)
    try:
        while True:
            state = call(client, f"status?since_seq={seq}&wait_ms=40")
            elapsed = (time.perf_counter() - start) * 1000
            if any(e["kind"] == "ptt_started" and e["capture_id"] == capture["capture_id"]
                   for e in state["events"]):
                break
            require(elapsed < 500, f"old cloud request still blocks PTT after {elapsed:.1f} ms")
        require(elapsed < 500 and not pending.result(timeout=1)["text"], "stale or slow replacement")
        print(f"replacement while old HTTP pending: {elapsed:.1f} ms")
    finally:
        call(client, "ptt/cancel", capture)
    while call(client, "status")["capturing"]:
        require(time.perf_counter() - start < 2, "replacement PTT did not cancel")
        time.sleep(0.02)


def canceled_ptt_limit(client, epoch):
    """Two abandoned uploads may drain; no third HTTP request until a slot returns."""
    entered = [threading.Event(), threading.Event()]
    release = threading.Event()
    requests = []

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            body = self.rfile.read(int(self.headers["Content-Length"]))
            if b"RIFF" not in body:
                self.send_error(400)
                return
            requests.append(self.path)
            index = len(requests) - 1
            if index < len(entered):
                entered[index].set()
                if not release.wait(8):
                    self.send_error(408)
                    return
            data = json.dumps({"text": f"reply-{index}"}).encode()
            self.send_response(200)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server, closing(
            HTTPConnection("127.0.0.1", client.port, timeout=15)) as peer:
        peer.voice_admin_token = client.voice_admin_token
        capture = {"controller_epoch": epoch, "capture_id": secrets.token_hex(16)}
        call(client, "config", {"asr": {"provider": "cloud",
             "cloud_base_url": f"http://127.0.0.1:{server.server_port}/v1"}})
        before = call(client, "mode", {"mode": "ptt", "controller_epoch": epoch})
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            with ThreadPoolExecutor(max_workers=1) as pool:
                try:
                    for event in entered:
                        call(client, "ptt/start", capture)
                        pending = pool.submit(call, peer, "ptt/stop", capture)
                        require(event.wait(2), "missing PTT upload")
                        call(client, "ptt/cancel", capture)
                        result = pending.result(timeout=.5)
                        require(result["canceled"] and not result["text"], "canceled PTT was delivered")
                    call(client, "ptt/start", capture)
                    try:
                        call(client, "ptt/stop", capture)
                    except RuntimeError as e:
                        require("cloud_stt_busy" in str(e), "unrelated PTT failure")
                    else:
                        raise RuntimeError("third concurrent cloud upload admitted")
                    require(len(requests) == 2, "unexpected request before old replies")
                finally:
                    release.set()
            deadline = time.monotonic() + 2
            while True:
                call(client, "ptt/start", capture)
                try:
                    result = call(client, "ptt/stop", capture)
                    break
                except RuntimeError as e:
                    if "cloud_stt_busy" not in str(e) or time.monotonic() > deadline:
                        raise
                    time.sleep(.02)
            status = call(client, f"status?since_seq={before['latest_seq']}")
            finals = [e["text"] for e in status["events"] if e["kind"] == "asr_final"]
            require(result["text"] == "reply-2" and finals == ["reply-2"]
                    and requests == ["/v1/audio/transcriptions"] * 3,
                    "stale PTT final, duplicate upload or failed recovery")
            call(client, "mode", {"mode": "off"})
            print("PASS two canceled PTTs, bounded busy refusal, only fresh final after recovery")
        finally:
            release.set()
            server.shutdown()
            thread.join()


def exercise(client, mode, epoch, rearm):
    entered, release = threading.Event(), threading.Event()
    calls = []
    old = "/v1/audio/transcriptions"
    new = "/next" + old

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            data = self.rfile.read(int(self.headers["Content-Length"]))
            if self.path not in (old, new) or b"RIFF" not in data:
                self.send_error(400)
                return
            calls.append(self.path)
            if len(calls) == 1:
                entered.set()
                if not release.wait(8):
                    self.send_error(408)
                    return
            body = json.dumps({"text": f"fixture-{len(calls)}"}).encode()
            self.send_response(200)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    batch, fresh = recordings()
    with HTTPServer(("127.0.0.1", 0), Handler) as server, closing(
            HTTPConnection("127.0.0.1", client.port, timeout=20)) as uploader:
        uploader.voice_admin_token = client.voice_admin_token
        url = f"http://127.0.0.1:{server.server_port}"
        call(client, "config", {"asr": {"provider": "cloud", "cloud_base_url": url + "/v1"}})
        grant = {} if epoch is None else {"controller_epoch": epoch}
        before = call(client, "mode", {"mode": "dual", **grant})
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            with ThreadPoolExecutor(max_workers=1) as pool:
                pending = pool.submit(call, uploader, "inject_wav", batch)
                try:
                    require(entered.wait(8), "missing first transcription")
                    if mode == "route":
                        changed = call(client, "config", {
                            "asr": {"cloud_base_url": url + "/next/v1"},
                            "vad": {"voice_input_enabled": True, "hands_free_enabled": True}, **grant})
                        require(changed["hands_free_enabled"], "fresh explicit consent lost")
                        seq = changed["latest_seq"]
                    else:
                        call(client, "mode", {"mode": mode, **grant})
                        seq = call(client, "mode", {"mode": "dual", **grant})["latest_seq"]
                    if rearm:
                        replace_while_waiting(client, epoch, pending, seq)
                finally:
                    release.set()
                result = pending.result(timeout=15)
            state = call(client, f"status?since_seq={seq}")
            stale = [e["kind"] for e in state["events"] if e["kind"] in (
                "vad_started", "asr_partial", "asr_final", "barge_in", "error")]
            print(f"dual -> {mode} -> dual: uploads={calls}, late events={stale}")
            require(calls == [old] and not stale and not result["text"] and not state["capturing"]
                    and state["total_utterances"] == before["total_utterances"],
                    "audio crossed microphone consent boundary")
            result = call(client, "inject_wav", fresh)
            state = call(client, "status")
            require(calls == [old, new if mode == "route" else old] and result["text"] == "fixture-2"
                    and state["total_utterances"] == before["total_utterances"] + 1,
                    "fresh consent did not admit exactly one new utterance")
            call(client, "mode", {"mode": "off"})
        finally:
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--bundle", type=Path, required=True)
    parser.add_argument("--legacy-baseline", action="store_true", help="only for a pre-controller daemon")
    parser.add_argument("--route-only", action="store_true", help="switch destinations with a WAV in flight")
    parser.add_argument("--rearm", action="store_true", help="start new PTT before old HTTP reply")
    args = parser.parse_args()
    if args.rearm and args.legacy_baseline:
        parser.error("--rearm requires the controller protocol")
    env = dict(os.environ, MOT_VOICE_DISABLE_HW_AUDIO="1",
               MOT_SHERPA_BUNDLE_DIR=str(args.bundle.resolve(strict=True)))
    for key in ("MOT_SHERPA_WORKER_EXE", "MOT_SHERPA_MODEL_DIR"):
        env.pop(key, None)
    with private_daemon(args.exe, env=env) as (client, proc):
        ready(client, proc)
        with nullcontext() if args.legacy_baseline else controller(client) as epoch:
            for mode in (("route",) if args.route_only else ("ptt", "off", "route")):
                exercise(client, mode, epoch, args.rearm)
            if args.rearm and not args.route_only:
                canceled_ptt_limit(client, epoch)
    print("PASS no old WAV tail, no stale final, fresh VAD recovered once per grant")
