"""Pinned Sherpa -> headless testbed -> platform -> provider -> Windows TTS.

Only the external LLM is a loopback fixture. No microphone, speaker, existing
accounts, service discovery, shared session or external network is needed.
"""

import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import secrets
import subprocess
import tempfile
import threading
import time

from paired_ptt_builds import REFERENCE, fingerprints
from probe_first_partial import digest
from probe_sherpa_bundle import MODEL, ready
from probe_voice_access import require
from probe_voice_latency import call
from sherpa_children import private_daemon
from probe_voice_platform import platform
from roundtrip_recovery import cancel_first_press, interrupt_boot

HERE = Path(__file__).resolve().parent
WAV = HERE / "fixtures/ptt-first-partial/frames-80.wav"
# First VAD on the pre-pin daemon (7dccdd86f5b3), without an idle stop.
# PTT has a different result, independently checked in probe_sherpa_bundle.
COMMAND = "你准备好了吗"
REPLY = "我已经准备好了。"
SLOT = "voice-roundtrip"


@contextmanager
def local_planner():
    calls = []

    class Planner(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            calls.append(request)
            plan = {"reply_text": REPLY, "steps": [], "goal_status": "completed",
                    "intent_summary": "回答准备状态", "plan_summary": "只回答，不操作游戏",
                    "audience": "player_only", "memory_note": None}
            response = {"id": "local-roundtrip", "choices": [{"index": 0, "finish_reason": "stop",
                        "message": {"role": "assistant", "content": json.dumps(plan, ensure_ascii=False)}}],
                        "usage": {"prompt_tokens": 210, "completion_tokens": 40, "total_tokens": 250}}
            body = json.dumps(response, ensure_ascii=False).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    with ThreadingHTTPServer(("127.0.0.1", 0), Planner) as server:
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}/v1", calls
        finally:
            server.shutdown()
            thread.join()


@contextmanager
def child(command, env, stdout=subprocess.PIPE):
    with subprocess.Popen(command, env=env, stdout=stdout,
                          creationflags=subprocess.CREATE_NO_WINDOW) as proc:
        try:
            yield proc
        finally:
            if proc.poll() is None:
                proc.terminate()
            proc.wait(timeout=5)


@contextmanager
def provider(exe, scratch, url):
    key = secrets.token_hex(32)
    env = dict(os.environ, MOT_PROVIDER_API_KEY=key, MOT_AI_API_KEY="fixture-only",
               MOT_AI_BASE_URL=url, MOT_AI_MODEL="local-roundtrip", MOT_AI_STYLE="auto",
               MOT_AI_PROFILE="standard", MOT_PROVIDER_RELAY_TOKEN="")
    cmd = [exe, "--listen", "127.0.0.1:0", "--provider-id", SLOT, "--planner", "llm",
           "--db", scratch / "provider.sqlite", "--price-per-call", "3", "--price-per-1k-tokens", "10"]
    with ThreadPoolExecutor(max_workers=1) as pool, child(cmd, env) as proc:
        line = pool.submit(proc.stdout.readline).result(timeout=15).decode().strip()
        require(line.startswith("MOT_PROVIDER_READY 127.0.0.1:"), "private provider failed to start")
        yield {"base_url": "http://" + line.split()[1], "api_key": key}


def bind_failure(error):
    # Authentication errors may include untrusted upstream text. Only report
    # known local categories, never echo a message, endpoint, key or Hub ID.
    if not isinstance(error, str):
        return "unknown"
    labels = {
        "provider relay authorization rejected": "relay_auth",
        "provider relay credential conflict": "relay_conflict",
        "provider relay tunnel timed out connecting": "relay_timeout",
        "invalid provider open_session response": "open_response",
        "provider open_session identity mismatch": "open_identity",
    }
    if error in labels:
        return labels[error]
    if error.startswith("provider open_session failed: authorize_failed: "):
        code = error.split(": ", 3)[2]
        if code in {"hub_not_connected_to_relay", "hub_downlink_disconnected",
                    "hub_downlink_backpressured", "relay_reply_timeout", "core_reply_mismatch"}:
            return code
        return "authorize"
    if error.startswith("provider open_session failed: "):
        return "open_session"
    return "unknown"


def api(peer, path, body=None, token=""):
    headers = {"Content-Type": "application/json"}
    if token:
        headers["Authorization"] = "Bearer " + token
    data = json.dumps(body) if body is not None else None
    peer.request("POST" if data else "GET", "/api/v1/" + path, data, headers)
    response = peer.getresponse()
    value = json.loads(response.read())
    if response.status != 200 or not value.get("ok"):
        stage = " stage=" + bind_failure(value.get("error")) if path == "games/bind" else ""
        raise RuntimeError(f"platform {path}: HTTP {response.status}{stage}")
    return value


def until(game, check, label):
    deadline = time.monotonic() + 15
    while not check():
        require(game.poll() is None and time.monotonic() < deadline, f"game stopped or timeout: {label}")
        time.sleep(0.06)


def exercise(game, root, client, peer, token, calls, args, proc):
    until(game, (root / "connected").is_file, "testbed registration")
    post = lambda path, body=None: api(peer, path, body, token)
    game_info = post("games/bind", {"slot_id": SLOT, "provider_id": SLOT})
    require(game_info["binding"]["proactive_enabled"] is False, "unexpected proactive session")
    initial = post("billing/ledger")["user"]["credit_balance"]
    epoch = post("voice/status")["controller_epoch"]
    post("voice/mode", {"mode": "dual", "controller_epoch": epoch})
    if args.worker_fault:
        cancel_first_press(client, proc, args.bundle, args.worker_fault, epoch)
    audio = base64.b64encode(WAV.read_bytes()).decode()
    call(client, "tts/stop", {})  # should not manufacture 220 ms of echo protection
    result = call(client, "inject_wav", {"mode": "vad", "wav_base64": audio})
    engine = "sherpa-onnx/" + MODEL
    require(result["text"] == COMMAND and result["asr_engine"] == engine,
            f"unexpected VAD fixture transcript: {result['text']!r} engine={result['asr_engine']}")
    until(game, lambda: any(e["kind"] == "tts_finished" for e in call(client, "status")["events"]),
          "companion TTS")
    until(game, lambda: len(post("billing/ledger")["ledger"]) >= 2, "usage settlement")
    post("voice/mode", {"mode": "off"})
    (root / "settled").touch()
    require(game.wait(timeout=8) == 0, "testbed failed to settle")
    data = json.loads((root / "game.json").read_text(encoding="utf-8"))
    require(data["commits"] == [[COMMAND, "hands_free_vad", engine, "🎙 语音执行：" + COMMAND]]
            and data["accepted"] == [COMMAND], "unexpected game commit, label or Origin receipt")
    require(data["chats"] == [["player_only", REPLY]], "unexpected or duplicate companion chat")
    require(len(calls) == 1, f"expected one provider inference, got {len(calls)}")
    prompt = calls[0]["messages"][-1]["content"]
    payload = json.loads(prompt.split("<UNTRUSTED_GAME_DATA>\n", 1)[1].split("\n</UNTRUSTED_GAME_DATA>", 1)[0])
    require((payload.get("active_goal") or {}).get("objective") == COMMAND
            or payload.get("player_command") == COMMAND, "voice command missing from provider input")
    status = call(client, "status")
    events = status["events"]
    require([e["text"] for e in events if e["kind"] == "asr_final"] == [COMMAND]
            and status["total_utterances"] == 1 and not status["mic_hw_active"]
            and status["interaction_mode"] == "off", "unexpected recording or duplicate final")
    require([(e["kind"], e["text"]) for e in events if e["kind"].startswith("tts_") or e["kind"] == "error"]
            == [("tts_started", REPLY), ("tts_finished", REPLY)]
            and status["last_tts_engine"].startswith("windows-tts/"), "unexpected playback events")
    ledger = post("billing/ledger")
    require([e["kind"] for e in ledger["ledger"]] == ["companion_usage", "signup_grant"]
            and ledger["user"]["credit_balance"] == initial - 6, "wrong or duplicate charge")
    print("PASS 1 VAD final -> 1 headless subtitle and Origin receipt -> 1 Provider prompt -> "
          "1 private chat -> 1 Windows TTS (virtual sink); 1 trial debit, 6 credits")


def roundtrip(args, root, client, endpoint, calls, proc):
    db = root / "account.json"
    account = {"username": "roundtrip", "password": secrets.token_hex(16)}
    with platform(args.platform, db, client) as (peer, _):
        owner = api(peer, "auth/register", account)["user"]["user_id"]
    with platform(args.platform, db, client, owner) as (peer, ports):
        token = api(peer, "auth/login", account)["token"]
        api(peer, "providers", endpoint, token)
        env = dict(os.environ, MOT_SLOT_ID=SLOT, MOT_SKIP_AUTOSIZE="1",
                   MOT_VOICE_TOKEN=client.voice_game_token, MOT_ROUNDTRIP_DIR=str(root),
                   MOT_ORIGIN_URL="http://" + ports["origin_addr"], MOT_VOICE_URL=f"http://127.0.0.1:{client.port}",
                   G2A_HUB_RUNTIME_FILE=str(root / "absent.json"))
        for key in ("MOT_PROVIDER_API_KEY", "MOT_VOICE_ADMIN_TOKEN", "MOT_SCENE_ID", "MOT_VOICE_ALLOW_WAV_INJECTION"):
            env.pop(key, None)
        cmd = [args.godot, "--headless", "--path", HERE.parents[2] / "games/mot_testbed",
               "--log-file", root / "game.log", "--script", "res://tests/voice_roundtrip.gd"]
        with child(cmd, env, subprocess.DEVNULL) as game:
            try:
                exercise(game, root, client, peer, token, calls, args, proc)
            except Exception:
                print("game exit:", game.poll(), "planner requests:", len(calls),
                      "voice events:", [e["kind"] for e in call(client, "status")["events"]])
                if (root / "game.log").is_file():
                    lines = (root / "game.log").read_text(encoding="utf-8", errors="replace").splitlines()
                    print("game diagnostics:", [s[:140] for s in lines if s.startswith((
                        "✓", "!", "▸", "SCRIPT ERROR", "ERROR:", "VOICE_PROBE"))][-8:])
                raise
        require("SCRIPT ERROR" not in (root / "game.log").read_text(encoding="utf-8"), "game script error")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--worker-fault", choices=("boot", "idle"))
    for binary in ("godot", "platform", "provider", "voice", "bundle"):
        parser.add_argument("--" + binary, required=True, type=lambda s: Path(s).resolve(strict=True))
    args = parser.parse_args()
    _, pinned = fingerprints(json.loads(REFERENCE.read_text(encoding="utf-8")))
    require(digest(WAV) == pinned[WAV.name], "unexpected WAV fixture")
    os.environ["MOT_VOICE_DISABLE_HW_AUDIO"] = "1"
    env = dict(os.environ, MOT_SHERPA_BUNDLE_DIR=str(args.bundle))
    for key in ("MOT_SHERPA_WORKER_EXE", "MOT_SHERPA_MODEL_DIR"):
        env.pop(key, None)
    with tempfile.TemporaryDirectory(prefix="mot-roundtrip-") as tmp, local_planner() as (url, calls):
        root = Path(tmp)
        with provider(args.provider, root, url) as endpoint, private_daemon(args.voice, env=env) as (client, proc):
            if args.worker_fault == "boot":
                interrupt_boot(client, proc, args.bundle)
            else:
                ready(client, proc)
            roundtrip(args, root, client, endpoint, calls, proc)


if __name__ == "__main__":
    main()
