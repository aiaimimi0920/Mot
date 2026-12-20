"""Assemble an isolated Mot Sherpa directory from already available local assets."""

import argparse
import hashlib
from pathlib import Path
import re
import shutil


PIN = Path(__file__).with_name("sherpa-win-x64-v1.sha256")


def local(path, *, strict=True):
    if path.absolute().drive.lower() != "c:":
        raise ValueError("use a local C: path")
    resolved = path.resolve(strict=strict)
    if resolved.drive.lower() != "c:":
        raise ValueError("path resolves outside C:")
    return resolved


def check(path, expected):
    with path.open("rb") as stream:
        if hashlib.file_digest(stream, "sha256").hexdigest() != expected:
            raise ValueError(f"{path.name}: digest mismatch")


def stage(runtime, model, destination):
    sources = {}
    for line in PIN.read_text(encoding="utf-8").splitlines():
        match = re.fullmatch(r"([0-9a-f]{64})  ([a-z0-9_-]+(?:\.int8)?\.(?:dll|exe|onnx|txt))", line)
        if not match or match[2] in sources:
            raise ValueError("invalid or duplicate Sherpa pin")
        name = match[2]
        source = (runtime if name.endswith((".dll", ".exe")) else model) / name
        path = local(source)
        check(path, match[1])
        sources[name] = (path, match[1])
    if len(sources) != 9:
        raise ValueError("incomplete Sherpa pin")
    root = local(destination, strict=False)
    root.mkdir(exist_ok=False)
    for name, (path, expected) in sources.items():
        with path.open("rb") as src, (root / name).open("xb") as dst:
            shutil.copyfileobj(src, dst)
        check(root / name, expected)
    print(f"PASS {PIN.stem}: verified {len(sources)} staged files in {root}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runtime", type=Path, required=True)
    parser.add_argument("--model", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True, help="new directory, never overwritten")
    args = parser.parse_args()
    stage(args.runtime, args.model, args.out)
