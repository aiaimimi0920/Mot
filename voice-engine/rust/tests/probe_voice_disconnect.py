"""Kill only our own headless controller with a VAD request in flight."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, contextmanager
from http.client import HTTPConnection
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time

from probe_sherpa_bundle import ready
from probe_voice_access import delayed_recognizer, require
from probe_voice_consent import recordings
from probe_voice_latency import call
from sherpa_children import private_daemon
from voice_controller import controller, poll


@contextmanager
def game_process(godot, client, scratch):
    project = Path(__file__).resolve().parents[3] / "games/mot_testbed"
    env = dict(os.environ, MOT_VOICE_TOKEN=client.voice_game_token,
               MOT_VOICE_URL=f"http://127.0.0.1:{client.port}", MOT_VOICE_DISCONNECT_DIR=str(scratch))
    for key in ("MOT_VOICE_ADMIN_TOKEN", "MOT_PROVIDER_API_KEY", "MOT_VOICE_ALLOW_WAV_INJECTION"):
        env.pop(key, None)
    with subprocess.Popen([godot, "--headless", "--path", project, "--log-file", scratch / "game.log",
                           "--script", "res://tests/voice_disconnect.gd"], env=env,
                          creationflags=subprocess.CREATE_NO_WINDOW) as game:
        try:
            yield game
        finally:
            if game.poll() is None:
                game.kill()
            game.wait(timeout=5)


def await_marker(game, marker):
    deadline = time.monotonic() + 8
    while not marker.is_file():
        require(game.poll() is None and time.monotonic() < deadline, "missing " + marker.name)
        time.sleep(.02)


def disconnect(client, godot, scratch):
    batch, fresh = recordings()
    with delayed_recognizer(client, scratch), game_process(godot, client, scratch) as game, closing(
            HTTPConnection("127.0.0.1", client.port, timeout=15)) as sender:
        sender.voice_admin_token = client.voice_admin_token
        await_marker(game, scratch / "listening")
        # Stay alive past one watchdog interval. Admin status reads never count as a controller.
        until = time.monotonic() + 3.5
        while time.monotonic() < until:
            require(game.poll() is None and call(client, "status")["hands_free_enabled"],
                    "healthy controller lost its grant")
            time.sleep(.1)
        with ThreadPoolExecutor(max_workers=1) as pool:
            pending = pool.submit(call, sender, "inject_wav", batch)
            try:
                await_marker(game, scratch / "decoding")
                require(game.poll() is None, "game exited before fault injection")
                game.kill()
                game.wait(timeout=5)
                started = time.monotonic()
                while True:
                    state = call(client, "status")
                    elapsed = time.monotonic() - started
                    if state["interaction_mode"] == "off" or elapsed > 2:
                        break
                    time.sleep(.02)
                print(f"after game exit: mode={state['interaction_mode']} elapsed_ms={elapsed*1000:.1f}")
                require(elapsed <= 2 and state["interaction_mode"] == "off" and not state["capturing"]
                        and not state["mic_hw_active"], "game exit did not revoke microphone access")
            finally:
                (scratch / "canceled").touch()
            result = pending.result(timeout=8)
        require(not result["text"] and not call(client, "status")["total_utterances"],
                "late VAD final committed after game exit")
        with controller(client) as epoch:
            require(call(client, "status")["interaction_mode"] == "off", "automatic reopen")
            call(client, "mode", {"mode": "dual", "controller_epoch": epoch})
            result = call(client, "inject_wav", fresh)
            require(result["text"] == "新指令" and call(client, "status")["total_utterances"] == 1,
                    "stale audio submitted or fresh utterance not delivered once")
    print("PASS headless game crash during STT: revoked, no stale final or tail, fresh grant recovered")


def stalled(client):
    with closing(HTTPConnection("127.0.0.1", client.port, timeout=4)) as socket:
        epoch = poll(socket, client)["controller_epoch"]
        start = time.monotonic()
        call(client, "config", {"controller_epoch": epoch,
                               "vad": {"voice_input_enabled": True, "hands_free_enabled": True}})
        entered = call(client, "status")
        require(entered["hands_free_enabled"], "operator did not activate an attached controller")
        # Leave TCP connected. Neither admin reads nor game-role diagnostics are heartbeats.
        with closing(HTTPConnection("127.0.0.1", client.port, timeout=4)) as observer:
            observer.voice_admin_token = client.voice_game_token
            while True:
                state = call(client, "status")
                game_view = call(observer, "status")
                elapsed = time.monotonic() - start
                if state["interaction_mode"] == "off" or elapsed > 4:
                    break
                time.sleep(.04)
            require(2.8 <= elapsed <= 4 and state["interaction_mode"] == game_view["interaction_mode"] == "off"
                    and state["events"][-1]["detail"] == "controller_timeout", "stalled game retained microphone")
        with controller(client) as fresh:
            require(fresh != epoch, "new controller inherited the expired session")
            try:
                call(client, "mode", {"mode": "dual", "controller_epoch": epoch})
            except RuntimeError as err:
                require("409 voice_controller_changed" in str(err), "wrong stale operator error")
            else:
                raise RuntimeError("operator's old grant reopened the microphone")
            call(client, "mode", {"mode": "ptt", "controller_epoch": fresh})
            socket.request("GET", "/voice/v1/controller",
                           headers={"Authorization": "Bearer " + client.voice_game_token})
            refused = socket.getresponse()
            require(refused.status == 409 and json.loads(refused.read())["error"] == "voice_controller_expired",
                    "expired connection reclaimed the controller")
            require(call(client, "status")["interaction_mode"] == "push_to_talk_only",
                    "closing expired controller revoked replacement")
            call(client, "mode", {"mode": "off"})
    print(f"PASS stalled controller with TCP open: off after {elapsed:.3f}s; stale heartbeat refused")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--godot", type=Path, required=True)
    parser.add_argument("--bundle", type=Path, required=True)
    args = parser.parse_args()
    os.environ["MOT_VOICE_DISABLE_HW_AUDIO"] = "1"
    env = dict(os.environ, MOT_SHERPA_BUNDLE_DIR=str(args.bundle.resolve(strict=True)))
    for key in ("MOT_SHERPA_WORKER_EXE", "MOT_SHERPA_MODEL_DIR"):
        env.pop(key, None)
    with private_daemon(args.exe, env=env) as (client, proc), tempfile.TemporaryDirectory(
            prefix="mot-disconnect-") as tmp:
        ready(client, proc)
        disconnect(client, args.godot, Path(tmp))
        stalled(client)
