"""Reset a real game epoch while a loopback STT holds a hands-free WAV."""

import argparse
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


def exercise(client, godot, scratch):
    env = dict(os.environ, MOT_VOICE_DISABLE_HW_AUDIO="1", MOT_VOICE_TOKEN=client.voice_game_token,
               MOT_VOICE_URL=f"http://127.0.0.1:{client.port}", MOT_VOICE_SCENE_SCRATCH=str(scratch))
    for key in ("MOT_VOICE_ADMIN_TOKEN", "MOT_PROVIDER_API_KEY", "MOT_VOICE_ALLOW_WAV_INJECTION"):
        env.pop(key, None)
    project = Path(__file__).resolve().parents[3] / "games" / "mot_testbed"
    wav = recordings()[1]
    with delayed_recognizer(client, scratch), (scratch / "stdout.log").open("x+b") as output, subprocess.Popen(
            [godot, "--headless", "--verbose", "--path", project, "--log-file", scratch / "game.log",
             "--script", "res://tests/voice_scene_boundary.gd"], env=env,
            stdout=output, stderr=subprocess.STDOUT) as game:
        try:
            deadline = time.monotonic() + 30
            while not (scratch / "armed").exists():
                if game.poll() is not None or time.monotonic() >= deadline:
                    if game.poll() is None:
                        game.kill()
                    game.wait(timeout=5)
                    output.seek(0)
                    detail = output.read().decode("utf-8", errors="replace")[-800:]
                    raise RuntimeError(f"game did not arm VAD (exit={game.poll()}): {detail}")
                time.sleep(.02)
            old = call(client, "inject_wav", wav)
            # Cancellation can wake the pipeline before the game observes the reset response.
            deadline = time.monotonic() + 5
            while not (scratch / "canceled").exists():
                require(game.poll() is None and time.monotonic() < deadline, "game did not acknowledge reset")
                time.sleep(.01)
            fresh = call(client, "inject_wav", wav)
            game.wait(timeout=15)
            output.seek(0)
            log = output.read()
        finally:
            if game.poll() is None:
                game.kill()
                game.wait(timeout=5)
        status = call(client, "status")
        finals = [event["text"] for event in status["events"] if event["kind"] == "asr_final"]
        print(f"old={old['text']!r} fresh={fresh['text']!r} finals={finals!r}")
        require(game.returncode == 0 and b"MOT_VOICE_SCENE_PASS" in log and b"SCRIPT ERROR" not in log,
                "game scene regression: " + log.decode("utf-8", errors="replace")[-800:])
        require(not old["text"] and fresh["text"] == "新指令" and finals == ["新指令"]
                and status["total_utterances"] == 1 and status["interaction_mode"] == "off",
                "unexpected old or duplicate final")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--godot", type=Path, required=True)
    parser.add_argument("--bundle", type=Path, required=True)
    args = parser.parse_args()
    env = dict(os.environ, MOT_VOICE_DISABLE_HW_AUDIO="1", MOT_SHERPA_BUNDLE_DIR=str(args.bundle.resolve(strict=True)))
    for key in ("MOT_SHERPA_WORKER_EXE", "MOT_SHERPA_MODEL_DIR"):
        env.pop(key, None)
    with private_daemon(args.exe, env=env) as (client, proc), tempfile.TemporaryDirectory(
            prefix="mot-scene-", dir="C:/Users/Public/nas_home/AI/GameEditor/linshi") as scratch:
        ready(client, proc)
        exercise(client, args.godot.resolve(strict=True), Path(scratch))
    print("PASS headless game epoch change: only the new voice command entered the SDK queue")
