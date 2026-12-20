"""Build a local Windows companion candidate, never an installer or a release."""

import argparse
import hashlib
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
SCRATCH = Path("C:/Users/Public/nas_home/AI/GameEditor/linshi")
VOICE = ROOT / "voice-engine/rust"
GAME = ROOT / "games/mot_testbed"
HUB = ROOT / "intelligent-hub"
sys.path.insert(0, str(VOICE))
from stage_sherpa_bundle import local, stage


def game_pack(out):
    files = {"main.tscn": GAME / "main.tscn"}
    for folder in ("core", "scenes", "addons/g2a_origin"):
        for path in (GAME / folder).rglob("*"):
            if path.suffix in (".gd", ".tscn"):
                if local(path) != path:
                    raise ValueError(f"linked game file: {path}")
                files[path.relative_to(GAME).as_posix()] = path
    # Include the imported class index, never the editor's runtime, user
    # preferences, test drivers or import cache. Do not build from stale names.
    cache = ".godot/global_script_class_cache.cfg"
    index = local(GAME / cache).read_text(encoding="utf-8")
    registered = re.findall(r'"path": "res://([^"]+)"', index)
    declared = [name for name, path in files.items() if path.suffix == ".gd" and
                re.search(r"^class_name\s+", path.read_text(encoding="utf-8"), re.M)]
    if not declared or sorted(registered) != sorted(declared):
        raise ValueError("stale class index: import games/mot_testbed with MiDot first")
    project = local(GAME / "project.godot").read_text(encoding="utf-8")
    project += "\n[debug]\nfile_logging/enable_file_logging=false\n"
    with zipfile.ZipFile(out, "x") as pack:
        def add(name, data):
            # File mtimes are not part of the game or the launcher's pin.
            pack.writestr(zipfile.ZipInfo(name), data, compress_type=zipfile.ZIP_DEFLATED)

        for name, path in sorted(files.items()):
            add(name, path.read_bytes())
        add(cache, index)
        add("project.godot", project)


def digest(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def build(midot, sherpa):
    scratch = local(SCRATCH)
    root = Path(tempfile.mkdtemp(prefix="mot-companion-", dir=scratch))
    env = dict(os.environ, TEMP=str(scratch), TMP=str(scratch), GOWORK="off")
    go = local(Path(shutil.which("go.exe") or "go.exe"))

    def compile_go(name, *options):
        subprocess.run([go, "build", "-trimpath", *options, "-o", root / (name + ".exe"),
                        "./cmd/" + name], cwd=HUB, env=env, check=True)

    game_pack(root / "game.zip")
    stage(sherpa, sherpa, root / "sherpa")
    for name, source in (("mot-game.exe", midot),
                         ("mot-voiced.exe", VOICE / "target/release/mot-voiced.exe"),
                         ("mot-providerd.exe", ROOT / "computation-core/rust/target/release/mot-providerd.exe")):
        with local(source).open("rb") as src, (root / name).open("xb") as dst:
            shutil.copyfileobj(src, dst)
    compile_go("mot-platform")
    pins = ""
    for name in ("mot-platform.exe", "mot-providerd.exe", "mot-voiced.exe", "mot-game.exe", "game.zip"):
        sha = digest(root / name)
        print(name, sha, flush=True)
        pins += sha
    compile_go("mot-companion", "-ldflags", "-X main.payloadSHA256=" + pins)
    print("mot-companion.exe", digest(root / "mot-companion.exe"))
    print("CANDIDATE", root)
    return root


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--midot", type=Path, required=True)
    parser.add_argument("--sherpa", type=Path, required=True)
    args = parser.parse_args()
    build(local(args.midot), local(args.sherpa))
