"""Exercise an isolated mot-voiced, including actual HTTP framing and process startup."""

import argparse
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import secrets
import subprocess
import tempfile
import threading
import time

from probe_voice_latency import call
from voice_controller import controller


def require(condition, detail):
    if not condition:
        raise RuntimeError(detail)


def startup(exe):
    env = dict(os.environ, MOT_VOICE_DISABLE_HW_AUDIO="1")
    for key in ("MOT_VOICE_TOKEN", "MOT_VOICE_ADMIN_TOKEN", "MOT_VOICE_ALLOW_WAV_INJECTION"):
        env.pop(key, None)
    for address, expected in (("127.0.0.1:0", "missing MOT_VOICE_TOKEN"),
                              ("0.0.0.0:0", "voice_requires_loopback")):
        result = subprocess.run([exe, "--no-config-file", "--listen", address],
                                env=env, capture_output=True, timeout=5)
        require(result.returncode == 1 and expected.encode() in result.stderr,
                "startup did not reject invalid listener or missing token")
        require(b"listening on" not in result.stderr, "unexpected listener on startup failure")
        env["MOT_VOICE_TOKEN"] = secrets.token_hex(32)


@contextmanager
def delayed_recognizer(client, scratch):
    """Order the race by handshake, not by guessing a decoding latency."""
    transcripts = ["旧指令", "新指令"]

    class Handler(BaseHTTPRequestHandler):
        def do_POST(self):
            payload = self.rfile.read(int(self.headers["Content-Length"]))
            if self.path != "/v1/audio/transcriptions" or not transcripts or b"RIFF" not in payload:
                self.send_error(400)
                return
            text = transcripts.pop(0)
            if text == "旧指令":
                (scratch / "decoding").touch()
                deadline = time.monotonic() + 5
                while not (scratch / "canceled").is_file():
                    if time.monotonic() >= deadline:
                        self.send_error(408)
                        return
                    time.sleep(0.01)
            reply = json.dumps({"text": text}).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(reply)))
            self.end_headers()
            self.wfile.write(reply)

    with HTTPServer(("127.0.0.1", 0), Handler) as server:
        call(client, "config", {"asr": {"provider": "cloud",
             "cloud_base_url": f"http://127.0.0.1:{server.server_port}/v1"}})
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            yield
            require(not transcripts, "missing cloud fixture requests")
        finally:
            server.shutdown()
            thread.join()


def probe(client, proc, godot):
    deadline = time.monotonic() + 15
    while True:
        try:
            status = call(client, "status")
            break
        except ConnectionRefusedError:
            require(time.monotonic() < deadline and proc.poll() is None, "voice process not ready")
            client.close()
            time.sleep(0.05)
    require(status["interaction_mode"] == "off" and not status["mic_hw_active"]
            and not status["push_to_talk_enabled"], "unexpected startup capture")
    game = client.voice_game_token
    admin = client.voice_admin_token

    def request(method, path, code, token="", body=None, origin=False):
        headers = {"Authorization": "Bearer " + token} if token else {}
        if origin:
            headers["Origin"] = "https://example.test"
        client.request(method, "/voice/v1/" + path, json.dumps(body) if body else None, headers)
        response = client.getresponse()
        raw = response.read()
        require(response.status == code, f"{method} {path}: {response.status}, expected {code}")
        require(not response.getheader("Access-Control-Allow-Origin"), "unexpected CORS")
        require(response.getheader("Cache-Control") == "no-store", "cacheable voice response")
        require(game.encode() not in raw and admin.encode() not in raw, "credential in reply")
        return json.loads(raw)

    # First request reuses the authenticated socket. Prior requests confer no rights.
    for path in ("status", "config", "health"):
        request("GET", path, 401)
    request("GET", "status", 401, secrets.token_hex(32))
    for path in ("mode", "ptt/start", "tts/speak", "inject_wav"):
        request("POST", path, 401, body={"mode": "dual"})
    request("POST", "mode", 403, game, {"mode": "dual"}, origin=True)
    request("GET", "config", 403, game)
    request("POST", "config", 403, game, {"vad": {"voice_input_enabled": True}})
    request("POST", "inject_wav", 403, game)
    request("POST", "inject_wav", 400, admin, {"wav_path": "unused.wav"})
    status = request("GET", "status", 200, game)
    require(status["interaction_mode"] == "off" and "config" not in status, "unexpected game state")
    require(not status["capturing"] and not status["total_utterances"], "unauthorized side effect")
    require("config" in request("GET", "config", 200, admin), "admin configuration unavailable")
    capture = {"capture_id": secrets.token_hex(16)}
    request("POST", "ptt/start", 400, game)
    require(request("POST", "ptt/start", 409, game, capture)["error"] == "voice_input_disabled",
            "PTT bypassed disabled input")
    request("POST", "mode", 400, game, {"mode": "off", "hands_free_enabled": True})
    request("GET", "controller", 403, admin)
    request("POST", "controller/reset", 401)
    request("POST", "controller/reset", 403, admin, {"controller_epoch": 1})
    request("POST", "controller/reset", 409, game, {"controller_epoch": 1})
    request("POST", "mode", 409, game, {"mode": "ptt"})
    request("POST", "mode", 409, admin, {"mode": "dual"})
    request("POST", "config", 409, admin, {"vad": {"voice_input_enabled": True}})
    with controller(client) as epoch:
        request("GET", "controller", 409, game)
        for invalid in ({}, {"controller_epoch": 0}, {"controller_epoch": str(epoch)},
                        {"controller_epoch": epoch, "mode": "dual"}):
            request("POST", "controller/reset", 400, game, invalid)
        request("POST", "controller/reset", 409, game, {"controller_epoch": epoch + 1})
        boundary = request("POST", "controller/reset", 200, game, {"controller_epoch": epoch})
        require(boundary["controller_epoch"] == epoch and type(boundary["vad_valid_after_seq"]) is int
                and "config" not in boundary and call(client, "status")["interaction_mode"] == "off",
                "scene change reopened input, changed the controller or disclosed settings")
        request("POST", "mode", 409, game, {"mode": "ptt", "controller_epoch": epoch + 1})
        status = request("POST", "mode", 200, game, {"mode": "ptt", "controller_epoch": epoch})
        require(status["interaction_mode"] == "push_to_talk_only" and "config" not in status,
                "mode not updated or exposed private settings")
        request("POST", "ptt/start", 409, game, capture)
        capture["controller_epoch"] = epoch
        require(request("POST", "ptt/start", 200, game, capture)["capturing"], "PTT start failed")
        request("POST", "ptt/stop", 409, game, {"capture_id": secrets.token_hex(16)})
        request("POST", "controller/reset", 409, game, {"controller_epoch": epoch - 1})
        request("POST", "controller/reset", 200, game, {"controller_epoch": epoch})
        state = call(client, "status")
        require(state["interaction_mode"] == "push_to_talk_only"
                and any(e["kind"] == "ptt_expired" and e["capture_id"] == capture["capture_id"]
                        for e in state["events"]), "scene reset lost PTT ownership boundary")
        require(request("POST", "ptt/stop", 200, game, capture).get("empty"), "old PTT survived reset")
        capture["capture_id"] = secrets.token_hex(16)
        require(request("POST", "ptt/start", 200, game, capture)["capturing"], "fresh PTT failed")
        request("POST", "ptt/cancel", 200, game, capture)
        request("POST", "mode", 200, game, {"mode": "off"})
    status = call(client, "ptt/stop", capture)
    require(status.get("empty") and not call(client, "status")["total_utterances"],
            "canceled PTT committed")
    print("PASS voice startup, per-request role isolation, preflight, PTT gating and cancellation")
    if godot:
        env = dict(os.environ, MOT_VOICE_TOKEN=game, MOT_VOICE_URL=f"http://127.0.0.1:{client.port}")
        env.pop("MOT_VOICE_ADMIN_TOKEN", None)
        project = Path(__file__).resolve().parents[3] / "games" / "mot_testbed"
        with tempfile.TemporaryDirectory(prefix="mot-ptt-") as tmp, delayed_recognizer(client, Path(tmp)):
            env["MOT_VOICE_ACCESS_SCRATCH"] = tmp
            result = subprocess.run([godot, "--headless", "--path", project, "--log-file",
                                     Path(tmp) / "game.log", "--script", "res://tests/voice_access.gd"],
                                    env=env, timeout=30, capture_output=True)
            if result.returncode:
                status = call(client, "status")
                print("voice failure trace:", status["interaction_mode"], status["capture_mode"],
                      status["active_asr_route"], "sherpa_ready:", status["sherpa_ready"],
                      [(e["seq"], e["kind"]) for e in status["events"]])
            require(result.returncode == 0 and b"MOT_VOICE_ACCESS_PASS" in result.stdout
                    and b"SCRIPT ERROR" not in result.stderr, "game voice controller probe failed: "
                    + result.stderr.decode("utf-8", errors="replace")[-800:])
        status = call(client, "status")
        require(status["interaction_mode"] == "off", "game did not disable input")
        finals = [event["text"] for event in status["events"] if event["kind"] == "asr_final"]
        require(finals == ["新指令"] and status["total_utterances"] == 1, "stale or duplicate final")
        print("PASS headless game + real mot-voiced + delayed loopback STT: 0 stale, 1 fresh")


if __name__ == "__main__":
    from sherpa_children import private_daemon
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--godot", type=Path)
    parser.add_argument("--platform", type=Path)
    args = parser.parse_args()
    os.environ["MOT_VOICE_DISABLE_HW_AUDIO"] = "1"
    startup(args.exe.resolve(strict=True))
    with private_daemon(args.exe) as (connection, process):
        probe(connection, process, args.godot)
        if args.platform:
            from probe_voice_platform import verify_platform
            with controller(connection):
                verify_platform(args.platform.resolve(strict=True), connection)
