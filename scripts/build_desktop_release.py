"""Build the Windows first-delivery trio, without rebuilding unrelated SDKs."""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import zipfile

ROOT = Path(__file__).resolve().parents[1]
RELEASES = ROOT / "release-artifacts"
SKIP = {".git", ".godot", "__pycache__", "node_modules", "bin", "obj", "build", "dist", "target"}


def run(command: list[str], cwd: Path = ROOT) -> None:
    subprocess.run(command, cwd=cwd, check=True)


def source_files(folder: Path):
    for path in sorted(folder.rglob("*")):
        if not path.is_file() or any(part in SKIP for part in path.relative_to(folder).parts):
            continue
        if path.suffix in {".pyc", ".pyo", ".db", ".log", ".exe", ".dll", ".pdb", ".zip"}:
            continue
        yield path


def zip_tree(folder: Path, archive: Path, prefix: str = "") -> None:
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as output:
        for path in sorted(folder.rglob("*")):
            if path.is_file():
                output.write(path, str(Path(prefix) / path.relative_to(folder)))


def copy_game(demo: Path, target: Path, scene: str, title: str) -> None:
    if not (demo / "scenes" / (scene + ".tscn")).is_file():
        raise ValueError("Missing game entry scene: " + scene)
    settings = (demo / "project.godot").read_text(encoding="utf-8")
    original = 'run/main_scene="res://scenes/main.tscn"'
    if settings.count(original) != 1:
        raise ValueError("Unexpected demo main scene; cannot prepare game entry point")
    shutil.copytree(demo, target)
    project = target / "project.godot"
    project.write_text(settings.replace(
        original, f'run/main_scene="res://scenes/{scene}.tscn"',
    ).replace(
        'config/name="G2A V0.0.1 Companion Demo"', f'config/name="{title}"',
    ), encoding="utf-8")


def write_json(path: Path, data: dict) -> None:
    path.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def package_sources(output: Path) -> dict[str, str]:
    hashes = {}
    with zipfile.ZipFile(output / "corresponding-source.zip", "w", zipfile.ZIP_DEFLATED) as archive:
        for name in ("computation-core/src", "computation-core/tests", "intelligent-hub", "interaction-origin/gdscript", "scripts"):
            for path in source_files(ROOT / name):
                relative = path.relative_to(ROOT).as_posix()
                hashes[relative] = hashlib.sha256(path.read_bytes()).hexdigest()
                archive.write(path, relative)
        for name in (
            "computation-core/LICENSE", "computation-core/pyproject.toml", "computation-core/README.md",
            "interaction-origin/LICENSE", "docs/FIRST_DELIVERY.md",
        ):
            path = ROOT / name
            if path.is_file():
                hashes[name] = hashlib.sha256(path.read_bytes()).hexdigest()
                archive.write(path, name)
    return hashes


def build(output: Path, build_python: Path) -> None:
    output = output.resolve()
    # All overwrite-capable build operations stay inside this repository's release tree.
    if not output.is_relative_to(RELEASES.resolve()) or output == RELEASES.resolve():
        raise ValueError("Output must be a child of this repository's release-artifacts directory")
    if os.name != "nt" or output.drive.upper() != "C:":
        raise ValueError("This first-delivery builder requires local Windows C: storage")
    if output.exists():
        raise FileExistsError("Use a new output directory; existing delivery packages are never overwritten")
    output.mkdir(parents=True)
    work = ROOT / "build" / "desktop-agent"
    work.mkdir(parents=True, exist_ok=True)
    os.environ["PYINSTALLER_CONFIG_DIR"] = str(work / "cache")
    hub = output / "Hub"
    hub.mkdir()
    run(["go", "build", "-p", "3", "-trimpath", "-ldflags=-s -w",
         "-o", str(hub / "intelligent-hub.exe"), "./cmd/intelligent-hub"], ROOT / "intelligent-hub")
    shutil.copy2(ROOT / "intelligent-hub/LICENSE", hub / "LICENSE")
    run([
        str(build_python), "-m", "PyInstaller", "--noconfirm", "--onedir", "--windowed",
        "--name", "g2a-agent", "--paths", str(ROOT / "computation-core/src"),
        "--distpath", str(output), "--workpath", str(work / "work"),
        "--specpath", str(work), "--noupx", str(ROOT / "scripts/desktop_agent_entry.py"),
    ])
    agent = output / "g2a-agent"
    shutil.copy2(ROOT / "computation-core/LICENSE", agent / "LICENSE")
    # Ship the interpreter's license even when the freezer's own hooks omit it.
    base = Path(subprocess.check_output(
        [str(build_python), "-c", "import sys; print(sys.base_prefix)"], text=True,
    ).strip())
    for name in ("LICENSE.txt", "LICENSE"):
        if (base / name).is_file():
            shutil.copy2(base / name, agent / "CPython-LICENSE.txt")
            break
    for component in ("tcl8.6", "tk8.6"):
        license_path = base / "tcl" / component / "license.terms"
        if license_path.is_file():
            shutil.copy2(license_path, agent / f"{component}-LICENSE.txt")

    godot_source = ROOT / "interaction-origin/gdscript"
    demo = output / "GodotDemo"
    for path in source_files(godot_source / "demo_project"):
        relative = path.relative_to(godot_source / "demo_project")
        if relative.parts[0] in {"tests", "addons"}:
            # Tests live in corresponding-source; games install the canonical addon below.
            continue
        target = demo / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(path, target)
    addon = godot_source / "addons/g2a_origin"
    for path in source_files(addon):
        target = demo / "addons/g2a_origin" / path.relative_to(addon)
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(path, target)
    sokoban = output / "GodotSokoban"
    copy_game(demo, sokoban, "sokoban", "G2A Sokoban")
    cube = output / "GodotCube"
    copy_game(demo, cube, "cube", "G2A Cube")
    with zipfile.ZipFile(output / "godot-plugin-v0.0.1.zip", "w", zipfile.ZIP_DEFLATED) as archive:
        for path in source_files(addon):
            archive.write(path, "addons/g2a_origin/" + path.relative_to(addon).as_posix())
        archive.write(godot_source / "README.md", "G2A-PLUGIN-README.md")
        archive.write(ROOT / "interaction-origin/LICENSE", "G2A-PLUGIN-LICENSE")

    shutil.copy2(ROOT / "docs/FIRST_DELIVERY.md", output / "使用说明.md")
    hashes = package_sources(output)
    zip_tree(hub, output / "intelligent-hub-windows-x64.zip", "Hub")
    zip_tree(agent, output / "g2a-agent-windows-x64.zip", "g2a-agent")
    zip_tree(demo, output / "godot-demo-v0.0.1.zip", "GodotDemo")
    zip_tree(sokoban, output / "godot-sokoban-v0.0.1.zip", "GodotSokoban")
    zip_tree(cube, output / "godot-cube-v0.0.1.zip", "GodotCube")
    artifacts = {}
    for path in sorted(output.rglob("*")):
        if path.is_file():
            artifacts[path.relative_to(output).as_posix()] = hashlib.sha256(path.read_bytes()).hexdigest()
    write_json(output / "release-manifest.json", {
        "version": "0.0.1", "platform": "windows-amd64",
        "built_at": datetime.now(timezone.utc).isoformat(),
        "git_head": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
        "source_state": "working-tree (includes uncommitted audit fixes)",
        "source_sha256": hashes, "artifact_sha256": artifacts,
        "verification": "see *verification*.json receipts; each records its own outcome and scope",
        "requires": {"godot": "4.6 (tested target)", "agent_python_install": False},
    })
    print(f"DESKTOP_RELEASE_BUILT={output}", flush=True)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=RELEASES / ("desktop-v0.0.1-" + datetime.now().strftime("%Y%m%d-%H%M%S")))
    parser.add_argument("--python", type=Path, default=ROOT / ".venv-release/Scripts/python.exe")
    args = parser.parse_args()
    build(args.output, args.python)


if __name__ == "__main__":
    main()
