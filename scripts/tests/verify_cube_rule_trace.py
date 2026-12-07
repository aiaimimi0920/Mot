"""Run the offline Godot rules fixture and independently replay its fixed-seed turns."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from cube_delivery_checks import FACES, MOVES, apply_turn
from desktop_delivery_support import extract_verified

ROOT = Path(__file__).resolve().parents[2]
PROJECT = ROOT / "interaction-origin/gdscript/demo_project"


def unpack_rules(release, work):
    """Use only the two archives involved; neither loose release files nor checkout fixtures."""
    manifest = json.loads((release / "release-manifest.json").read_text(encoding="utf-8"))
    game, source = release / "godot-cube-v0.0.1.zip", release / "corresponding-source.zip"
    for path in (game, source):
        if hashlib.sha256(path.read_bytes()).hexdigest() != manifest["artifact_sha256"][path.name]:
            raise ValueError(f"Archive digest mismatch: {path.name}")
    extract_verified(game, work)
    project = work / "GodotCube"
    if not (project / "project.godot").is_file() or not (project / "scripts/cube_world.gd").is_file():
        raise ValueError("Cube project or game rules missing from packaged game")
    with zipfile.ZipFile(source) as archive:
        fixture = archive.read("interaction-origin/gdscript/demo_project/tests/cube_regressions.gd")
    (project / "tests").mkdir(exist_ok=True)
    (project / "tests/cube_regressions.gd").write_bytes(fixture)
    return project


def verify_trace(trace):
    if not isinstance(trace, list) or len(trace) != 100:
        raise ValueError("Expected 100 Godot rule trace steps")
    faces = {face: face * 9 for face in FACES}
    for index, step in enumerate(trace, 1):
        if not isinstance(step, dict) or step.get("move") not in MOVES:
            raise ValueError(f"Invalid turn at step {index}")
        faces = apply_turn(faces, step["move"])
        if step.get("faces") != faces:
            raise ValueError(f"Facelets differ at step {index} ({step['move']})")
    return len(trace)


def marker(output, prefix):
    lines = [line[len(prefix):] for line in output.splitlines() if line.startswith(prefix)]
    if len(lines) != 1:
        raise ValueError(f"Expected exactly one {prefix} marker")
    return json.loads(lines[0])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--godot", required=True)
    parser.add_argument("--release", type=Path, help="Test the packaged cube instead of the checkout")
    args = parser.parse_args()
    build = ROOT / "build"
    build.mkdir(exist_ok=True)
    work = Path(tempfile.mkdtemp(dir=build, prefix="cube-rules-"))
    project = unpack_rules(args.release, work) if args.release else PROJECT
    print(f"Rule project: {project}", flush=True)
    log = work / "godot.log"
    print(f"Godot log: {log}", flush=True)
    result = subprocess.run(
        [args.godot, "--headless", "--log-file", str(log), "--path", str(project),
         "--script", "res://tests/cube_regressions.gd"],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf-8", timeout=60,
    )
    errors = [line for line in result.stdout.splitlines() if "ERROR:" in line]
    # This fixture only instantiates cube_world; it never opens a connection.
    cert_error = "ERROR: Failed to read the root certificate store."
    if sys.platform == "win32" and cert_error in errors:
        print(f"Godot startup diagnostic (offline rules only): {cert_error}", file=sys.stderr)
        errors = [line for line in errors if line != cert_error]
    if result.returncode or errors:
        raise SystemExit(f"Godot exit={result.returncode}\n" + "\n".join(errors or result.stdout.splitlines()[-5:]))
    summary = marker(result.stdout, "G2A_CUBE_REGRESSIONS: ")
    if summary["failed"] != 0 or summary["checks"] <= 0:
        raise SystemExit(f"Godot rule checks failed: {summary}")
    count = verify_trace(marker(result.stdout, "G2A_CUBE_RULE_TRACE: "))
    print(f"PASS: {summary['checks']} Godot rule checks; {count}/{count} independent replay steps")


if __name__ == "__main__":
    main()
