"""Run only the offline Memory Match fixture, in a disposable Windows project."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import socket
import stat
import subprocess
import tempfile

DRIVER_SHA = "efbaaa3cf834d048aa5e242308cc265baf28952bb505d624cba491dffc082f4d"
MARKER = "MEMORY_KNOWN_PAIR PASS : pair=[1,4], flips=4, turns=2, mismatches=1, remaining_hidden=14"


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def plain(path):
    meta = path.lstat()
    if meta.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:
        raise ValueError(f"Refusing reparse point: {path}")
    if not (stat.S_ISDIR(meta.st_mode) or stat.S_ISREG(meta.st_mode)):
        raise ValueError(f"Refusing nonregular entry: {path}")


def copy_tree(src, dst):
    plain(src)
    if src.is_dir():
        dst.mkdir()
        for child in src.iterdir():
            if child.name not in {".git", ".godot"}:
                copy_tree(child, dst / child.name)
    else:
        shutil.copyfile(src, dst)


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--engine", type=Path, required=True)
    cli.add_argument("--testbed", type=Path, required=True)
    args = cli.parse_args()
    if os.name != "nt" or not hasattr(socket, "SO_EXCLUSIVEADDRUSE"):
        cli.error("A Windows exclusive loopback bind is mandatory.")
    if not args.engine.is_absolute() or not args.testbed.is_absolute():
        cli.error("Provide absolute trusted engine and Mot testbed paths.")
    plain(args.engine)
    plain(args.testbed)
    driver = Path(__file__).with_name("memory_known_pair.gd")
    if sha(driver) != DRIVER_SHA:
        cli.error("Fixture bytes differ from the QA receipt.")
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as reservation:
        reservation.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
        reservation.bind(("127.0.0.1", 1))  # deliberately never listen
        with tempfile.TemporaryDirectory(prefix="mot-memory-known-pair-") as tmp:
            sandbox = Path(tmp)
            project = sandbox / "project"
            project.mkdir()
            for item in ("main.tscn", "project.godot", "addons", "core", "scenes"):
                copy_tree(args.testbed / item, project / item)
            plain(args.testbed / ".godot")
            (project / ".godot").mkdir()
            cache = ".godot/global_script_class_cache.cfg"
            copy_tree(args.testbed / cache, project / cache)
            shutil.copyfile(driver, project / driver.name)
            identities = {
                "engine": sha(args.engine),
                "shell": sha(project / "core/testbed_shell.gd"),
                "sdk": sha(project / "addons/g2a_origin/g2a_origin_sdk.gd"),
                "scene": sha(project / "scenes/memory_match/memory_01_classic_16.tscn"),
            }
            env = {k: os.environ[k] for k in ("SystemRoot", "WINDIR") if k in os.environ}
            profile = sandbox / "profile"
            for key in ("APPDATA", "LOCALAPPDATA", "USERPROFILE", "HOME", "TEMP", "TMP",
                        "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME"):
                folder = profile / key
                folder.mkdir(parents=True)
                env[key] = str(folder)
            env["G2A_HUB_RUNTIME_FILE"] = str(profile / "absent-runtime.json")
            env["MOT_SKIP_AUTOSIZE"] = "1"
            result = subprocess.run(
                [str(args.engine), "--headless", "--path", str(project), "--script",
                 "res://memory_known_pair.gd"], cwd=project, env=env, timeout=15,
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                encoding="utf-8", errors="replace", check=False,
            )
            ok = result.returncode == 0 and result.stdout.splitlines().count(MARKER) == 1
            print(result.stdout, end="")
            print(json.dumps({"pass": ok, "engine_exit": result.returncode,
                              "driver_sha256": DRIVER_SHA, "sha256": identities,
                              "scenario": "offline_memory_match_known_pair"}))
            return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
