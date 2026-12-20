"""Optional real mot-platform leg of probe_voice_access; no shared discovery or account data."""

from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import http.client
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import tempfile

from probe_voice_latency import call


@contextmanager
def platform(exe, db, client, operator=""):
    env = dict(os.environ, MOT_PLATFORM_OPERATOR_USER_ID=operator,
               MOT_VOICE_DAEMON_URL=f"http://127.0.0.1:{client.port}",
               MOT_VOICE_ADMIN_TOKEN=client.voice_admin_token)
    env.pop("MOT_CREDIT_ISSUER_PUBLIC_KEY", None)
    env.pop("MOT_VOICE_TOKEN", None)
    cmd = [exe, "--origin-addr", "127.0.0.1:0", "--core-addr", "127.0.0.1:0",
           "--ui-addr", "127.0.0.1:0", "--no-runtime-file", "--print-ports-json", "--platform-db", db]
    with ThreadPoolExecutor(max_workers=1) as pool, subprocess.Popen(
            cmd, env=env, stdout=subprocess.PIPE, creationflags=subprocess.CREATE_NO_WINDOW) as child:
        try:
            ports = json.loads(pool.submit(child.stdout.readline).result(timeout=10))
            peer = http.client.HTTPConnection(ports["ui_addr"], timeout=8)
            try:
                yield peer, ports
            finally:
                peer.close()
        finally:
            if child.poll() is None:
                child.terminate()
            child.wait(timeout=5)


def logout_during_upload(peer, api, account, client, epoch):
    """100 Continue proves Go passed initial authorization and is waiting for the body."""
    for path, data in (("mode", {"mode": "dual"}),
                       ("config", {"vad": {"voice_input_enabled": True}})):
        token = api(peer, "auth/login", 200, body=account)["token"]
        body = json.dumps(dict(data, controller_epoch=epoch)).encode()
        with socket.create_connection((peer.host, peer.port), timeout=5) as conn:
            headers = (f"POST /api/v1/voice/{path} HTTP/1.1\r\nHost: {peer.host}:{peer.port}\r\n"
                       f"Authorization: Bearer {token}\r\nContent-Type: application/json\r\n"
                       f"Content-Length: {len(body)}\r\nExpect: 100-continue\r\nConnection: close\r\n\r\n")
            conn.sendall(headers.encode("ascii"))
            with conn.makefile("rb") as stream:
                if stream.readline(100) != b"HTTP/1.1 100 Continue\r\n" or stream.readline(100) != b"\r\n":
                    raise RuntimeError(f"{path}: upload did not reach the body reader")
                api(peer, "auth/logout", 200, token, {})
                conn.sendall(body)
                rejected = stream.readline(100).startswith(b"HTTP/1.1 401 ")
        state = call(client, "status")
        if not rejected or state["interaction_mode"] != "off" or state["controller_epoch"] != epoch:
            raise RuntimeError(f"{path}: logout did not fence the pending write; mode={state['interaction_mode']}")
    print("PASS logout during mode and config uploads: HTTP 401, same controller, microphone still off")


def verify_platform(exe, client):
    def api(peer, path, status, token="", body=None):
        headers = {"Authorization": "Bearer " + token} if token else {}
        headers["Content-Type"] = "application/json"
        peer.request("GET" if body is None else "POST", "/api/v1/" + path,
                     json.dumps(body) if body is not None else None, headers)
        reply = peer.getresponse()
        raw = reply.read()
        if reply.status != status or client.voice_admin_token.encode() in raw:
            raise RuntimeError(f"platform {path}: unexpected response ({reply.status})")
        return json.loads(raw)

    account = {"username": "voiceprobe", "password": secrets.token_hex(16)}
    with tempfile.TemporaryDirectory(prefix="mot-voice-hub-") as tmp:
        db = Path(tmp) / "platform.json"
        with platform(exe, db, client) as (peer, _):
            reg = api(peer, "auth/register", 200, body=account)
            api(peer, "voice/status", 401)
            api(peer, "voice/mode", 403, reg["token"], {"mode": "dual"})
        with platform(exe, db, client, reg["user"]["user_id"]) as (peer, _):
            api(peer, "voice/status", 403, reg["token"])
            token = api(peer, "auth/login", 200, body=account)["token"]
            state = api(peer, "voice/status", 200, token)
            if state["interaction_mode"] != "off":
                raise RuntimeError("unapproved platform capture")
            epoch = state["controller_epoch"]
            api(peer, "voice/mode", 409, token, {"mode": "ptt"})
            api(peer, "voice/config", 409, token, {"controller_epoch": epoch - 1,
                                                  "vad": {"voice_input_enabled": True}})
            if call(client, "status")["interaction_mode"] != "off":
                raise RuntimeError("stale management form opened the microphone")
            api(peer, "voice/config", 200, token, {"asr": {"provider": "local"}})
            api(peer, "voice/mode", 200, token, {"mode": "ptt", "controller_epoch": epoch})
            if call(client, "status")["interaction_mode"] != "push_to_talk_only":
                raise RuntimeError("platform mode change not observed at voice service")
            capture = {"capture_id": secrets.token_hex(16), "controller_epoch": epoch}
            call(client, "ptt/start", capture)
            saved = api(peer, "voice/config", 200, token, {"asr": {
                "provider": "auto", "cloud_base_url": f"http://127.0.0.1:{client.port}/unused"}})
            state = call(client, "status")
            if (saved.get("input_revoked") != "asr_destination_changed" or state["capturing"]
                    or state["interaction_mode"] != "off" or not call(client, "ptt/stop", capture).get("empty")
                    or not any(e["kind"] == "ptt_expired" and e["capture_id"] == capture["capture_id"]
                               for e in state["events"])):
                raise RuntimeError("destination change retained the old PTT grant")
            api(peer, "voice/mode", 200, token, {"mode": "ptt", "controller_epoch": epoch})
            api(peer, "voice/mode", 200, token, {"mode": "off"})
            if call(client, "status")["interaction_mode"] != "off":
                raise RuntimeError("platform did not revoke microphone access")
            api(peer, "auth/logout", 200, token, {})
            api(peer, "voice/config", 401, token)
            logout_during_upload(peer, api, account, client, epoch)
    print("PASS mot-platform + mot-voiced: roles, route revocation, PTT expiry, operator on/off and logout")
