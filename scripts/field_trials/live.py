"""Stage the unmodified canonical addon and run an isolated loopback business smoke."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

from verify import HERE, ROOT, GAME
sys.path.insert(0, str(HERE.parent))
from desktop_delivery_support import OwnedProcesses, PlayerHarness, records, read_json, wait_for


def verify_outcome(queues, effects, final):
    # A queue ACK alone does not prove gameplay. Check the acknowledged turns
    # against the two independently recorded Godot effects and final board.
    if len(queues) != 2 or len({r.get("queue") for r in queues if r.get("queue")}) != 2:
        raise AssertionError("expected two distinct queue receipts")
    if len(effects) != 2 or len({r.get("execution_id") for r in effects if r.get("execution_id")}) != 2:
        raise AssertionError("expected two distinct Godot executions")
    for turn, choice, status, resources, queue, effect in zip(
        (1, 2), ("固定索桥", "过桥"), ("playing", "won"),
        ((0, 1, 0, 3), (2, 1, 0, 2)), queues, effects,
    ):
        world = effect["world"]
        state = world["state"]
        actual = tuple(state.get(k) for k in ("岸位", "索桥", "绳", "体力"))
        if (queue.get("state"), queue.get("choice"), queue.get("applied_turn")) != ("completed", choice, turn):
            raise AssertionError(f"queue receipt does not confirm turn {turn}")
        if (world["id"], world["turn"], world["status"], actual) != ("01-01", turn, status, resources):
            raise AssertionError(f"Godot board does not confirm turn {turn}")
    if final != [effects[-1]["world"]]:
        raise AssertionError("observer and Godot disagree on the final board")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--godot", required=True, type=Path)
    parser.add_argument("--hub", required=True, type=Path)
    args = parser.parse_args()
    godot, hub_exe = str(args.godot.resolve(strict=True)), str(args.hub.resolve(strict=True))
    base = ROOT / "build/field-trials"
    base.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(dir=base))
    print(work, flush=True)
    game = work / "game"
    sdk = ROOT / "interaction-origin/gdscript"
    shutil.copytree(GAME, game, ignore=shutil.ignore_patterns(".godot"))
    shutil.copytree(sdk / "addons/g2a_origin", game / "addons/g2a_origin")
    online = game / "online"
    online.mkdir()
    for name in ("demo_game_connection.gd", "demo_lifecycle.gd"):
        shutil.copy2(sdk / "demo_project/scripts" / name, online)
    shutil.copy2(HERE / "bridge.gd", online)
    runtime = work / "hub.runtime.json"
    env = {k: os.environ[k] for k in ("SystemRoot","WINDIR","PATH","TEMP","TMP","LOCALAPPDATA","APPDATA","USERPROFILE") if k in os.environ}
    env.update(G2A_HUB_RUNTIME_FILE=str(runtime), PYTHONUTF8="1")
    cmd = [godot, "--headless", "--path", str(game)]
    # Generate the Godot class index. This is not a release clean-import certificate.
    with (work / "import.log").open("w", encoding="utf-8") as log:
        subprocess.run(cmd + ["--editor","--import","--log-file",str(work/"editor.log")],
                       stdout=log, stderr=subprocess.STDOUT, timeout=90, check=True, env=env)
    owned = OwnedProcesses()
    hub = None
    try:
        hub = owned.start([hub_exe, "-desktop", "-runtime-file", str(runtime),
                           "-open-dashboard=false", "-stdin-control"], work/"hub.log", env, work)
        wait_for(lambda: Path(str(runtime)+".pairing.json").exists() and runtime.exists(), "Hub startup", [hub])
        manifest = read_json(runtime)
        assert manifest["pid"] == hub.pid
        player = PlayerHarness(manifest["dashboard_url"])
        game_log = work / "game.log"
        origin = owned.start(cmd + ["--log-file", str(work/"engine.log"), "--", "--hub"], game_log, env, work)
        wait_for(lambda: "TRIAL_READY" in game_log.read_text(encoding="utf-8"), "Godot startup: see game.log", [hub,origin])
        agent_log = work / "agent.log"
        agent = owned.start([sys.executable, "-B", str(HERE/"agent.py"),str(runtime)], agent_log, env, work)
        prompt = wait_for(lambda: player.pending("scope_prompts"), "Agent scope: see agent.log", [hub,origin,agent])
        player.decide_scope(prompt[0], True)
        deadline = time.monotonic() + 45
        while agent.poll() is None and time.monotonic() < deadline:
            for pending in player.pending("queue_prompts"):
                assert player.decide_queue(pending, True)["ok"]
            time.sleep(.05)
        assert agent.poll() == 0, "Agent failed: see agent.log"
        effects = records(game_log, "TRIAL_EFFECT ")
        final = records(agent_log, "TRIAL_FINAL ")
        queues = records(agent_log, "TRIAL_RECEIPT ")
        verify_outcome(queues, effects, final)
        (game / "stop.fixture").touch()
        assert origin.wait(timeout=10) == 0
        assert not [s for s in game_log.read_text(encoding="utf-8").splitlines()
                    if "ERROR:" in s and s != "ERROR: Failed to read the root certificate store."]
    finally:
        try:
            if hub and hub.poll() is None:
                hub.stdin.write("stop\n")
                hub.stdin.flush()
                assert hub.wait(timeout=12) == 0
        finally:
            owned.cleanup()
    assert not owned.forced and not runtime.exists() and not Path(str(runtime)+".pairing.json").exists()
    receipt = {"scene":"01-01","planner":"offline-script","pids":[hub.pid,agent.pid,origin.pid],
               "queues":queues,"effects":effects,"final":final[0]}
    (work/"receipt.json").write_text(json.dumps(receipt, ensure_ascii=False, indent=2), encoding="utf-8")
    print("PASS: 2 completed queues; identical Agent/Godot terminal observation")


if __name__ == "__main__":
    main()
