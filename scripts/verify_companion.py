"""Exercise the Windows launcher and packed main scene, never a user's profile."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import http.client
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import socket
import subprocess
import sys
import tempfile
import time

from stage_companion import local, SCRATCH, VOICE

sys.path.insert(0, str(VOICE / "tests"))
from probe_voice_roundtrip import api, COMMAND, REPLY, local_planner, require
from companion_tree import inspect_tree, verify_exit
from sherpa_children import probe_load

FLAGS = subprocess.CREATE_NO_WINDOW


def wait_for(check, label, timeout=35):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if value := check():
            return value
        time.sleep(0.12)
    raise RuntimeError("timeout: " + label)


def wait_for_sherpa(read_status):
    """Keep the original deadline and require actual pinned worker inference."""
    def check():
        status = read_status()
        report = status["sherpa_warmup"]
        if report is None:
            return False
        elapsed = report["elapsed_ms"]
        require(type(elapsed) is int and elapsed >= 0, "missing boot duration")
        if report["failure"] is not None:
            reason = report["failure"]
            require(isinstance(reason, str) and re.fullmatch("[a-z_]{1,32}", reason),
                    "invalid boot diagnostic")
            raise RuntimeError(f"Sherpa warm-up failed: {reason} ({elapsed} ms); load={probe_load()}")
        if not status["sherpa_ready"]:
            return False
        require(status["sherpa_verified_bundle"] == "sherpa-win-x64-v1", "unexpected Sherpa bundle")
        print(f"SHERPA pinned worker warm in {elapsed} ms; load={probe_load()}", flush=True)
        return status

    return wait_for(check, "pinned local inference")


def closed(port):
    with socket.socket() as sock:
        sock.settimeout(0.4)
        return sock.connect_ex(("127.0.0.1", port)) != 0


def rejected(cmd, env, message):
    p = subprocess.run(cmd, creationflags=FLAGS, env=env, capture_output=True, timeout=20)
    require(p.returncode != 0 and not p.stdout and message in p.stderr,
            "missing rejection: " + message.decode())


@contextmanager
def launch(cmd, env, expected, *, fail_provider=False):
    if "--setup" not in cmd:
        print("BEFORE launcher load", probe_load(), flush=True)
    with ThreadPoolExecutor(max_workers=1) as pool, subprocess.Popen(
            cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, creationflags=FLAGS, env=env) as p:
        handles, peer = [], None
        try:
            line = pool.submit(p.stdout.readline).result(timeout=80)
            match = re.fullmatch(rb"MOT_COMPANION_UI http://127\.0\.0\.1:(\d+)\r?\n", line)
            if not match:
                if p.poll() is None:
                    p.wait(timeout=5)
                raise RuntimeError("launcher startup failed: " + p.stderr.read(256).decode(errors="replace"))
            port = int(match[1])
            peer = http.client.HTTPConnection("127.0.0.1", port, timeout=20)
            peer.request("GET", "/")
            response = peer.getresponse()
            page = response.read().decode()
            mode = "setup" if "--setup" in cmd else "session"
            require(response.status == 200 and f'data-mode="{mode}"' in page and
                    response.getheader("Cache-Control") == "no-store", "unexpected desktop UI")
            yield peer
            inspect_tree(p, cmd[0].parent, expected, handles, fail_provider)
        finally:
            if peer:
                peer.close()
            if p.poll() is None:
                p.terminate()
            p.wait(timeout=10)
            verify_exit(handles)
        diagnostic = p.stderr.read().strip()
        expected_error = b"mot-companion: mot-providerd.exe exited (code 1)" if fail_provider else b""
        require(not p.stdout.read() and diagnostic == expected_error, "unexpected launcher diagnostics")
        wait_for(lambda: closed(port), "private UI still listening", 8)


def denied(peer, path, status, token="", body=None):
    headers = {"Authorization": "Bearer " + token, "Content-Type": "application/json"}
    peer.request("POST" if body is not None else "GET", "/api/v1/" + path,
                 None if body is None else json.dumps(body), headers)
    reply = peer.getresponse()
    reply.read()
    require(reply.status == status, f"{path} expected {status}, got {reply.status}")


def rebind(post, slot, calls, count):
    seen, core = set(), set()
    for i in range(count + 1):
        binding = post("games/bind", {"slot_id": slot, "provider_id": "mot-local"})["binding"]
        require(binding["proactive_enabled"] is False and binding["slot_id"] == slot and
                binding["provider_id"] == "mot-local", "unexpected binding policy or identity")
        session, g2a = binding["provider_session_id"], binding["g2a_session_id"]
        require(session and g2a and session not in seen and g2a not in core, "reused closed session")
        seen.add(session)
        core.add(g2a)
        if i < count:
            post("games/unbind", {"slot_id": slot})
            require(not post("games/summary")["bindings"], "detached session still visible")
    require(not calls and post("billing/ledger")["user"]["credit_balance"] == 50,
            "model request or charge on bind")
    info = post("providers/probe", {"provider_id": "mot-local"})["info"]
    require(info["active_sessions"] == 1 and info["connected_hubs"] == 1,
            "unexpected live Provider session or Hub count after binding")
    print(f"BIND {len(seen)} unique Provider and G2A sessions, {count} explicit unbinds", flush=True)
    return binding


def exercise(peer, account, other, stale, calls, rebinds):
    denied(peer, "games/summary", 401)
    denied(peer, "auth/register", 403, body=account)
    denied(peer, "voice/status", 401, stale)
    foreign = api(peer, "auth/login", other)["token"]
    denied(peer, "games/bind", 403, foreign, {})
    denied(peer, "voice/status", 403, foreign)
    login = api(peer, "auth/login", account)
    require(login["operator"] is True, "operator missing")
    token = login["token"]
    post = lambda path, body=None: api(peer, path, body, token)
    denied(peer, "providers", 403, token, {})
    provider, = post("providers")["providers"]
    require(provider["provider_id"] == "mot-local" and provider["online"] and provider["ai_configured"]
            and provider["has_api_key"] and "api_key" not in provider, "unexpected provider registration")
    post("providers/probe", {"provider_id": "mot-local"})
    voice = wait_for_sherpa(lambda: post("voice/status"))
    require(voice["controller_epoch"] > 0
            and not voice["mic_hw_active"] and voice["interaction_mode"] == "off", "unsafe voice startup")
    wait_for(lambda: any(s["player_online"] for s in post("games/summary")["slots"]), "game registration")
    summary = post("games/summary")
    slot, = summary["slots"]
    origin = http.client.HTTPConnection(summary["origin_addr"], timeout=5)
    try:
        origin.request("POST", "/g2a/v1/origin", "{}")
        reply = origin.getresponse()
        reply.read()
        require(reply.status == 401, "anonymous Origin accepted")
    finally:
        origin.close()
    require(not summary["bindings"] and not calls and post("billing/ledger")["user"]["credit_balance"] == 50,
            "implicit binding or spending")
    binding = rebind(post, slot["slot_id"], calls, rebinds)
    req = {"request_id": secrets.token_hex(16), "command": COMMAND, "slot_id": slot["slot_id"],
           "provider_session_id": binding["provider_session_id"]}
    result = post("games/invoke", req)
    replay = post("games/invoke", dict(req, receipt_only=True))
    require(replay["billing"]["entry_id"] == result["billing"]["entry_id"], "receipt mismatch")
    wait_for(lambda: post("voice/status")["total_tts_spoken"] == 1, "packed game callback to TTS")
    wait_for(lambda: not post("voice/status")["tts_speaking"], "virtual playback idle")
    status = post("voice/status")
    require(status["last_tts_text"] == REPLY and status["last_tts_engine"].startswith("windows-tts/")
            and not status["mic_hw_active"] and status["total_utterances"] == 0, "TTS or input mismatch")
    ledger = post("billing/ledger")
    require([e["kind"] for e in ledger["ledger"]] == ["companion_usage", "signup_grant"]
            and ledger["user"]["credit_balance"] == 46 and ledger["ledger"][0]["total_tokens"] == 250,
            "wrong or duplicate debit")
    require(len(calls) == 1 and COMMAND in calls[0]["messages"][-1]["content"], "unexpected model call")
    return token, int(summary["origin_addr"].split(":")[1]), int(provider["base_url"].split(":")[-1])


def verify(package, root, planner, calls, rebinds=0):
    account = {"username": "candidate", "password": secrets.token_hex(16)}
    other = {"username": "another", "password": secrets.token_hex(16)}
    profile = root / "profile"
    cmd = [package / "mot-companion.exe", "--data", profile]
    env = dict(os.environ, TEMP=str(root), TMP=str(root), MOT_VOICE_TOKEN="invalid", MOT_VOICE_ADMIN_TOKEN="invalid",
               MOT_PROVIDER_API_KEY="invalid", MOT_PROVIDER_RELAY_TOKEN="invalid", MOT_PRICE_PER_CALL="100",
               MOT_AI_BASE_URL=planner, MOT_AI_MODEL="local-roundtrip", MOT_AI_API_KEY=secrets.token_hex(16),
               MOT_AI_STYLE="auto", MOT_AI_PROFILE="standard", MOT_VOICE_ALLOW_WAV_INJECTION="1",
               MOT_SHERPA_BUNDLE_DIR=str(root), MOT_ORIGIN_URL="http://127.0.0.1:1")
    with launch(cmd + ["--setup"], env, {"mot-platform.exe"}) as peer:
        reg = api(peer, "auth/register", account)
        api(peer, "auth/register", other)
        denied(peer, "voice/status", 403, reg["token"])
        rejected(cmd + ["--setup"], env, b"profile in use")
    owner = reg["user"]["user_id"]
    updated_key = secrets.token_hex(16)
    expected = {"mot-platform.exe", "mot-voiced.exe", "mot-providerd.exe", "mot-game.exe", "talk-local-asr-sherpa.exe"}
    with launch(cmd + ["--operator", owner, "--headless", "--use-env-ai"], env, expected) as peer:
        token, origin, provider = exercise(peer, account, other, reg["token"], calls, rebinds)
        settings = {"provider_id": "mot-local", "base_url": planner, "model": "local-roundtrip",
                    "api_style": "auto", "request_profile": "standard", "planner_mode": "llm"}
        denied(peer, "providers/config-ai", 502, token, dict(settings, base_url=planner + "/changed",
                                                            api_key="", keep_existing_key=True, verify=True))
        saved = api(peer, "providers/config-ai", dict(settings, api_key=updated_key), token)
        require(saved["provider"]["ai_configured"] and updated_key not in json.dumps(saved),
                "session-only AI update failed or returned a key")
    require(closed(origin) and closed(provider), "private service port left open")
    raw = (profile / "accounts.json").read_bytes()
    saved = json.loads(raw)
    require(not saved["providers"] and not saved["sessions"] and
            not any(x.encode() in raw for x in [reg["token"], token, env["MOT_AI_API_KEY"], account["password"]]),
            "profile leaked session credentials")
    database = list(profile.glob("provider.sqlite*"))
    require(database, "missing persistent Provider database")
    for file in database:
        raw = file.read_bytes()
        for marker in (env["MOT_AI_API_KEY"], updated_key, "ai_endpoint_config", "ai_endpoint_capabilities_cache"):
            require(marker.encode() not in raw, "AI setting in " + file.name)
    # Same profile after a forced exit. Inherited MOT_AI_* values are still set
    # in the parent, but this time there is no explicit consent to forward them.
    with launch(cmd + ["--operator", owner, "--headless"], env, expected, fail_provider=True) as peer:
        denied(peer, "games/summary", 401, token)
        fresh = api(peer, "auth/login", account)["token"]
        provider, = api(peer, "providers", token=fresh)["providers"]
        require(not provider["ai_configured"], "inherited previous AI settings")
        require(not api(peer, "games/summary", token=fresh)["bindings"] and
                api(peer, "billing/ledger", token=fresh)["user"]["credit_balance"] == 46,
                "binding restored or settlement lost")
        wait_for_sherpa(lambda: api(peer, "voice/status", token=fresh))
        require(len(calls) == 1, "model invoked again on restart")
    linked = root / "linked"
    linked.mkdir()
    (linked / "companion.lock").touch()
    source = root / "hardlink-source"
    source.touch()
    os.link(source, linked / "accounts.json")
    rejected([cmd[0], "--setup", "--data", linked], env, b"invalid profile entry")
    tampered = root / "altered"
    tampered.mkdir()
    (tampered / "sherpa").mkdir()
    shutil.copyfile(cmd[0], tampered / cmd[0].name)
    for name in ("mot-platform.exe", "mot-providerd.exe", "mot-voiced.exe", "mot-game.exe", "game.zip"):
        (tampered / name).touch()
    rejected([tampered / cmd[0].name, "--setup", "--data", profile], env, b"payload digest mismatch")
    print("PASS isolated setup, role access, no auto-bind, live packed scene, verified Sherpa ready, "
          "1 fixture call, 1 Windows TTS (virtual sink), 1 debit (-4), replay, restart, lock, hardlink, "
          "tamper, launcher kill and Provider failure cleanup")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--package", type=Path, required=True)
    parser.add_argument("--rebinds", type=int, default=0, help="explicit unbind/bind cycles before the command")
    args = parser.parse_args()
    if not 0 <= args.rebinds <= 50:
        parser.error("use 0 to 50 rebinds")
    package = local(args.package)
    if package.parent != local(SCRATCH) or not package.name.startswith("mot-companion-"):
        parser.error("use a fresh local candidate from stage_companion.py")
    root = Path(tempfile.mkdtemp(prefix="mot-session-", dir=local(SCRATCH)))
    print("EVIDENCE", root, flush=True)
    with local_planner() as (url, calls):
        verify(package, root, url, calls, args.rebinds)
